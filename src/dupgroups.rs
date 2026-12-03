//! The duplicate groups `markdup` marks and `dedup` resolves (0.43 on).
//!
//! Profiles are linked into groups in three ways, each a [`Reason`]:
//!
//! - **`record`**: the same file, platform, time and position (and the same
//!   `up` status). Before 0.43 `concat` joined such records into one profile;
//!   now `markpres` keeps records that overlap in pressure apart (the same cast
//!   stored again, at another binning, or different data), and they are linked
//!   here.
//! - **`copy`** (0.43.1 on): two such records that are copies, the same
//!   pressures, and temperature and salinity within
//!   [`ValuesOpts::copy_tolerance`] (0.01) at every level: identical, or one
//!   stored at lower precision. Their QC flags may differ.
//! - **`key`**: the same [`DupKey`] (date and rounded position, see
//!   [`crate::dupkey`]), the rule of ctddump 0.42 and earlier.
//! - **`values`**: the same data at nearly the same time and place under a
//!   key of its own, often under another platform code: the same number of
//!   levels, and in pressure order equal temperature and salinity at every level
//!   ([`ValuesOpts`]).
//!
//! Linked profiles form one group (transitively). `dedup` drops only the
//! obvious duplicates ([`Prof::drop`], 0.43.1 on):
//!
//! - by `key`, as ctddump 0.42 did: a record group counts as one profile (0.42
//!   joined it), and of the profiles with one key the one with the most levels
//!   is kept, then the first in the file; the others are dropped whole;
//! - by `copy`: of copies with the same values the first in the file is kept.
//!
//! Profiles linked by `record` or `values` are kept, both of them. In each
//! group one profile is marked [`Prof::keep`] (`dup_keep`): of those not
//! dropped, the most levels, then the first in the file. QC flags take no part
//! in either choice.
//!
//! Two streaming passes read the file: pass 1 reduces it to one [`Prof`] per
//! profile; pass 2 reads the levels of the profiles that need comparing (every
//! `record` group and the `values` candidates) and nothing else.

use std::collections::HashMap;
use std::error::Error;
use std::io::Write;
use std::path::Path;

use polars::prelude::*;

use crate::convert::common;
use crate::dupkey::{DupKey, KeyOpts};

pub type ProfileId = (String, u32);

/// How profiles with the same data under keys of their own are found.
#[derive(Clone, Debug)]
pub struct ValuesOpts {
    /// Look for them at all.
    pub enabled: bool,
    /// Largest time difference, in hours.
    pub max_hours: f64,
    /// Largest difference in longitude and in latitude, in degrees.
    pub max_deg: f64,
    /// Fewest levels (rows) a profile needs.
    pub min_levels: usize,
    /// Largest difference in temperature and in salinity at any level.
    pub tolerance: f64,
    /// Largest pressure difference at any level: this many dbar ...
    pub pres_tolerance: f64,
    /// ... plus this share of the pressure (a record converted from depth).
    pub pres_share: f64,
    /// `copy`: records with the same pressures whose temperature and salinity
    /// differ by at most this at every level (one stored at lower precision).
    pub copy_tolerance: f64,
}

impl Default for ValuesOpts {
    fn default() -> Self {
        ValuesOpts {
            enabled: true,
            max_hours: 24.0,
            max_deg: 0.1,
            min_levels: 5,
            tolerance: 0.005,
            pres_tolerance: 0.1,
            pres_share: 0.01,
            copy_tolerance: 0.01,
        }
    }
}

impl ValuesOpts {
    pub fn validate(&self) -> Result<(), Box<dyn Error>> {
        for (name, v) in [
            ("--values-max-hours", self.max_hours),
            ("--values-max-deg", self.max_deg),
            ("--values-tolerance", self.tolerance),
            ("--values-pres-tolerance", self.pres_tolerance),
            ("--values-pres-share", self.pres_share),
            ("--copy-tolerance", self.copy_tolerance),
        ] {
            if v.is_nan() || v < 0.0 {
                return Err(format!("{name} must be zero or positive, got {v}").into());
            }
        }
        if self.min_levels == 0 {
            return Err("--values-min-levels must be at least 1".into());
        }
        Ok(())
    }

    /// Add the settings to a metadata stamp.
    pub fn stamp(&self, step: crate::meta::Step) -> crate::meta::Step {
        step.with("values", self.enabled)
            .with("values_max_hours", self.max_hours)
            .with("values_max_deg", self.max_deg)
            .with("values_min_levels", self.min_levels)
            .with("values_tolerance", self.tolerance)
            .with("values_pres_tolerance", self.pres_tolerance)
            .with("values_pres_share", self.pres_share)
            .with("copy_tolerance", self.copy_tolerance)
    }
}

/// Why a profile is in a duplicate group: bits of [`Prof::reasons`].
pub const R_RECORD: u8 = 1;
pub const R_KEY: u8 = 2;
pub const R_VALUES: u8 = 4;
pub const R_COPY: u8 = 8;
/// The reason names, in the order `dup_reason` joins them with `+`.
pub const REASONS: [(u8, &str); 4] = [(R_COPY, "copy"), (R_RECORD, "record"), (R_KEY, "key"), (R_VALUES, "values")];

/// The `dup_reason` text for reason bits.
pub fn reason_str(bits: u8) -> String {
    REASONS.iter().filter(|(b, _)| bits & b != 0).map(|(_, n)| *n).collect::<Vec<_>>().join("+")
}

pub const COL_IS_DUP: &str = "is_dup";
pub const COL_DUP_GROUP: &str = "dup_group";
pub const COL_DUP_REASON: &str = "dup_reason";
pub const COL_DUP_KEEP: &str = "dup_keep";
pub const COL_DUP_DROP: &str = "dup_drop";

/// One profile, from pass 1.
#[derive(Debug, Clone)]
pub struct Prof {
    pub id: ProfileId,
    pub key: Option<DupKey>,
    pub up: bool,
    pub ts_ms: Option<i64>,
    pub lon: f64,
    pub lat: f64,
    pub profile_time: f64,
    /// The file of the profile's first row.
    pub filename: String,
    pub n_obs: u64,
    /// Levels with a bad flag (`3` or `4`) in `temp_qc`, `psal_qc` or `pres_qc`.
    pub n_bad: u64,
    /// First-seen order in the file.
    pub order: u32,
    sum_t: f64,
    n_t: u32,
    sum_s: f64,
    n_s: u32,
    pmin: f32,
    pmax: f32,
    /// Reason bits ([`R_RECORD`], ...); 0 outside a group.
    pub reasons: u8,
    /// The duplicate group (1-based), `None` outside one.
    pub group: Option<u32>,
    /// The profile that stands for its group (`dup_keep`): of those not
    /// dropped, the most levels, then the first in the file; `true` outside a
    /// group.
    pub keep: bool,
    /// `dedup` drops the profile (`dup_drop`): a duplicate by `key` or an exact
    /// `copy`.
    pub drop: bool,
}

/// One compared pair, for the pairs TSV: two profiles linked by `record` or
/// `values`, with how their QC flags compare at the levels they share.
#[derive(Debug, Clone)]
pub struct PairRow {
    pub group: u32,
    pub reason: u8,
    pub a: usize,
    pub b: usize,
    /// Levels of `b` matched with a level of `a` (see [`compare_levels`]).
    pub n_matched: u64,
    /// Matched levels whose temp, psal, pres flags differ.
    pub n_qc_diff: [u64; 3],
}

/// The groups of one file.
#[derive(Debug, Default)]
pub struct Analysis {
    pub profs: Vec<Prof>,
    pub index: HashMap<ProfileId, usize>,
    pub pairs: Vec<PairRow>,
    pub n_groups: u32,
}

impl Analysis {
    /// Whether `dedup` keeps the profile (unknown profiles are kept).
    pub fn keeps(&self, id: &ProfileId) -> bool {
        self.index.get(id).is_none_or(|&i| !self.profs[i].drop)
    }

    /// Per group, the profiles `dedup` keeps.
    pub fn survivors(&self) -> HashMap<u32, u32> {
        let mut m = HashMap::new();
        for p in self.profs.iter().filter(|p| !p.drop) {
            if let Some(g) = p.group {
                *m.entry(g).or_insert(0) += 1;
            }
        }
        m
    }
}

/// One level of a profile that is compared.
#[derive(Debug, Clone, Copy)]
struct Level {
    pres: f32,
    temp: f32,
    psal: f32,
    /// `temp_qc`, `psal_qc`, `pres_qc` as their first byte (0 when empty).
    qc: [u8; 3],
}

fn qc_byte(v: Option<&str>) -> u8 {
    v.and_then(|s| s.bytes().next()).unwrap_or(0)
}

/// A column cast to `dtype`, or typed nulls when the file has none.
fn opt_col(schema: &Schema, name: &str, dtype: DataType) -> Expr {
    if schema.contains(name) {
        col(name).cast(dtype)
    } else {
        lit(NULL).cast(dtype).alias(name)
    }
}

/// Read `src` and build its duplicate groups.
pub fn analyse(src: &Path, key: &KeyOpts, values: &ValuesOpts) -> Result<Analysis, Box<dyn Error>> {
    key.validate()?;
    values.validate()?;
    let scan = || {
        LazyFrame::scan_parquet(src, common::seq_scan_args()).map_err(|e| format!("Cannot scan {}: {}", src.display(), e))
    };
    let schema = scan()?.slice(0, 0).collect()?.schema();
    let up_expr = crate::dupkey::up_expr(&schema);
    let total = scan()?.select([len().alias("n")]).collect()?.column("n")?.u32()?.get(0).unwrap_or(0) as usize;
    let step = common::chunk_rows();
    let has_filename = schema.contains("filename");

    // ── Pass 1: one record per profile ──────────────────────────────────────
    let mut a = Analysis::default();
    let mut last: Option<usize> = None;
    let mut offset = 0usize;
    while offset < total {
        let count = step.min(total - offset);
        let df = scan()?
            .slice(offset as i64, count as IdxSize)
            .select([
                col("platform_code"),
                col("profile_no"),
                col("profile_time"),
                col("profile_timestamp").cast(DataType::Int64).alias("_ts"),
                col("longitude").cast(DataType::Float64).alias("_lon"),
                col("latitude").cast(DataType::Float64).alias("_lat"),
                up_expr.clone(),
                opt_col(&schema, "filename", DataType::String),
                opt_col(&schema, "pres", DataType::Float32),
                opt_col(&schema, "temp", DataType::Float32),
                opt_col(&schema, "psal", DataType::Float32),
                opt_col(&schema, "temp_qc", DataType::String),
                opt_col(&schema, "psal_qc", DataType::String),
                opt_col(&schema, "pres_qc", DataType::String),
            ])
            .collect()?;
        let pc = df.column("platform_code")?.str()?;
        let pn = df.column("profile_no")?.u32()?;
        let pt = df.column("profile_time")?.f64()?;
        let ts = df.column("_ts")?.i64()?;
        let lon = df.column("_lon")?.f64()?;
        let lat = df.column("_lat")?.f64()?;
        let up = df.column("_up")?.bool()?;
        let fname = df.column("filename")?.str()?;
        let pres = df.column("pres")?.f32()?;
        let temp = df.column("temp")?.f32()?;
        let psal = df.column("psal")?.f32()?;
        let qcs = [df.column("temp_qc")?.str()?, df.column("psal_qc")?.str()?, df.column("pres_qc")?.str()?];
        for i in 0..df.height() {
            let (code, no) = (pc.get(i).unwrap_or(""), pn.get(i).unwrap_or(0));
            let at = match last {
                Some(j) if a.profs[j].id.1 == no && a.profs[j].id.0 == code => j,
                _ => {
                    let id: ProfileId = (code.to_string(), no);
                    match a.index.get(&id) {
                        Some(&j) => j,
                        None => {
                            let (ts_ms, lo, la) = (ts.get(i), lon.get(i).unwrap_or(f64::NAN), lat.get(i).unwrap_or(f64::NAN));
                            let u = up.get(i).unwrap_or(false);
                            let j = a.profs.len();
                            a.profs.push(Prof {
                                id: id.clone(),
                                key: key.key_pass(ts_ms, lo, la, u),
                                up: u,
                                ts_ms,
                                lon: lo,
                                lat: la,
                                profile_time: pt.get(i).unwrap_or(f64::NAN),
                                filename: if has_filename { fname.get(i).unwrap_or("").to_string() } else { String::new() },
                                n_obs: 0,
                                n_bad: 0,
                                order: j as u32,
                                sum_t: 0.0,
                                n_t: 0,
                                sum_s: 0.0,
                                n_s: 0,
                                pmin: f32::INFINITY,
                                pmax: f32::NEG_INFINITY,
                                reasons: 0,
                                group: None,
                                keep: true,
                                drop: false,
                            });
                            a.index.insert(id, j);
                            j
                        }
                    }
                }
            };
            last = Some(at);
            let p = &mut a.profs[at];
            p.n_obs += 1;
            if qcs.iter().any(|q| matches!(q.get(i), Some("3") | Some("4"))) {
                p.n_bad += 1;
            }
            if let Some(v) = temp.get(i).filter(|v| v.is_finite()) {
                p.sum_t += v as f64;
                p.n_t += 1;
            }
            if let Some(v) = psal.get(i).filter(|v| v.is_finite()) {
                p.sum_s += v as f64;
                p.n_s += 1;
            }
            if let Some(v) = pres.get(i).filter(|v| v.is_finite()) {
                p.pmin = p.pmin.min(v);
                p.pmax = p.pmax.max(v);
            }
        }
        offset += count;
    }

    let n = a.profs.len();
    let mut uf = UnionFind::new(n);

    // `record`: the same file, platform, time, position and up status.
    type RecordKey<'a> = (&'a str, &'a str, Option<i64>, u64, u64, bool);
    let mut records: HashMap<RecordKey, Vec<usize>> = HashMap::new();
    for (i, p) in a.profs.iter().enumerate() {
        if p.ts_ms.is_none() || p.lon.is_nan() || p.lat.is_nan() {
            continue;
        }
        records
            .entry((p.filename.as_str(), p.id.0.as_str(), p.ts_ms, p.lon.to_bits(), p.lat.to_bits(), p.up))
            .or_default()
            .push(i);
    }
    let record_groups: Vec<Vec<usize>> = records.into_values().filter(|v| v.len() > 1).collect();
    let mut record_size = vec![1usize; n];
    for g in &record_groups {
        for &i in g {
            record_size[i] = g.len();
            uf.union(g[0], i);
        }
    }

    // `key`: the same key, beyond the profile's own record group.
    let mut keys: HashMap<&DupKey, Vec<usize>> = HashMap::new();
    for (i, p) in a.profs.iter().enumerate() {
        if let Some(k) = &p.key {
            keys.entry(k).or_default().push(i);
        }
    }
    let mut reasons = vec![0u8; n];
    for g in keys.values() {
        for &i in g {
            uf.union(g[0], i);
            if g.len() > record_size[i] {
                reasons[i] |= R_KEY;
            }
        }
    }

    // `values`: candidates by level count, time, position and mean values.
    let candidates = if values.enabled { value_candidates(&a.profs, values) } else { Vec::new() };

    // ── Pass 2: the levels of the profiles to compare ──────────────────────
    let mut need: HashMap<usize, Vec<Level>> = HashMap::new();
    for g in &record_groups {
        g.iter().for_each(|&i| {
            need.insert(i, Vec::new());
        });
    }
    for &(i, j) in &candidates {
        need.insert(i, Vec::new());
        need.insert(j, Vec::new());
    }
    if !need.is_empty() {
        let mut offset = 0usize;
        let mut last: Option<(usize, bool)> = None;
        while offset < total {
            let count = step.min(total - offset);
            let df = scan()?
                .slice(offset as i64, count as IdxSize)
                .select([
                    col("platform_code"),
                    col("profile_no"),
                    opt_col(&schema, "pres", DataType::Float32),
                    opt_col(&schema, "temp", DataType::Float32),
                    opt_col(&schema, "psal", DataType::Float32),
                    opt_col(&schema, "temp_qc", DataType::String),
                    opt_col(&schema, "psal_qc", DataType::String),
                    opt_col(&schema, "pres_qc", DataType::String),
                ])
                .collect()?;
            let pc = df.column("platform_code")?.str()?;
            let pn = df.column("profile_no")?.u32()?;
            let pres = df.column("pres")?.f32()?;
            let temp = df.column("temp")?.f32()?;
            let psal = df.column("psal")?.f32()?;
            let qcs = [df.column("temp_qc")?.str()?, df.column("psal_qc")?.str()?, df.column("pres_qc")?.str()?];
            for r in 0..df.height() {
                let (code, no) = (pc.get(r).unwrap_or(""), pn.get(r).unwrap_or(0));
                let (at, wanted) = match last {
                    Some((j, w)) if a.profs[j].id.1 == no && a.profs[j].id.0 == code => (j, w),
                    _ => {
                        let j = a.index[&(code.to_string(), no)];
                        (j, need.contains_key(&j))
                    }
                };
                last = Some((at, wanted));
                if !wanted {
                    continue;
                }
                need.get_mut(&at).expect("wanted").push(Level {
                    pres: pres.get(r).unwrap_or(f32::NAN),
                    temp: temp.get(r).unwrap_or(f32::NAN),
                    psal: psal.get(r).unwrap_or(f32::NAN),
                    qc: [qc_byte(qcs[0].get(r)), qc_byte(qcs[1].get(r)), qc_byte(qcs[2].get(r))],
                });
            }
            offset += count;
        }
        for v in need.values_mut() {
            // Stable, NaN pressures last.
            v.sort_by(|x, y| x.pres.partial_cmp(&y.pres).unwrap_or_else(|| x.pres.is_nan().cmp(&y.pres.is_nan())));
        }
    }

    // Verify the candidates level by level.
    let mut value_pairs = Vec::new();
    for &(i, j) in &candidates {
        if same_values(&need[&i], &need[&j], values) {
            uf.union(i, j);
            reasons[i] |= R_VALUES;
            reasons[j] |= R_VALUES;
            value_pairs.push((i, j));
        }
    }

    // `copy` and `record`: each pair of a record group, copies apart.
    let mut record_pairs = Vec::new();
    for g in &record_groups {
        for x in 0..g.len() {
            for y in x + 1..g.len() {
                let (i, j) = (g[x].min(g[y]), g[x].max(g[y]));
                let r = if same_copy(&need[&i], &need[&j], values.copy_tolerance) { R_COPY } else { R_RECORD };
                reasons[i] |= r;
                reasons[j] |= r;
                record_pairs.push((i, j, r));
            }
        }
    }

    // What `dedup` drops. By `key`, as 0.42: a record group is one unit (0.42
    // joined it into one profile); of the units with one key the one with the
    // most levels is kept, then the first in the file.
    let mut unit = (0..n).collect::<Vec<usize>>();
    for g in &record_groups {
        let first = *g.iter().min_by_key(|&&i| a.profs[i].order).expect("non-empty");
        g.iter().for_each(|&i| unit[i] = first);
    }
    let mut drop = vec![false; n];
    for g in keys.values() {
        let mut units: HashMap<usize, u64> = HashMap::new();
        for &i in g {
            *units.entry(unit[i]).or_insert(0) += a.profs[i].n_obs;
        }
        if units.len() < 2 {
            continue;
        }
        let best = units
            .iter()
            .max_by(|(&u, &nu), (&v, &nv)| nu.cmp(&nv).then(a.profs[v].order.cmp(&a.profs[u].order)))
            .map(|(&u, _)| u)
            .expect("two units");
        for &i in g {
            drop[i] |= unit[i] != best;
        }
    }
    // By `copy`: of copies the first in the file is kept.
    for &(i, j, r) in &record_pairs {
        if r == R_COPY {
            let later = if a.profs[i].order < a.profs[j].order { j } else { i };
            drop[later] = true;
        }
    }

    // Groups: components of two or more, numbered in order of their smallest
    // (key, platform, profile) member.
    let mut comps: HashMap<usize, Vec<usize>> = HashMap::new();
    for i in 0..n {
        comps.entry(uf.find(i)).or_default().push(i);
    }
    let mut groups: Vec<Vec<usize>> = comps.into_values().filter(|v| v.len() > 1).collect();
    let sort_key = |i: &usize| (a.profs[*i].key.clone(), a.profs[*i].id.clone());
    for g in groups.iter_mut() {
        g.sort_by_key(sort_key);
    }
    groups.sort_by_key(|g| sort_key(&g[0]));
    for (gi, g) in groups.iter().enumerate() {
        // The profile that stands for the group: of those not dropped (there is
        // always one), the most levels, then the first in the file.
        let best = *g
            .iter()
            .max_by(|&&x, &&y| {
                let (px, py) = (&a.profs[x], &a.profs[y]);
                drop[y].cmp(&drop[x]).then(px.n_obs.cmp(&py.n_obs)).then(py.order.cmp(&px.order))
            })
            .expect("non-empty group");
        for &i in g {
            let p = &mut a.profs[i];
            p.group = Some(gi as u32 + 1);
            p.reasons = reasons[i];
            p.keep = i == best;
            p.drop = drop[i];
        }
    }
    a.n_groups = groups.len() as u32;

    // The pairs compared: every pair of each record group, and the value pairs.
    for &(i, j, reason) in &record_pairs {
        let (n_matched, n_qc_diff) = compare_levels(&need[&i], &need[&j], None);
        a.pairs.push(PairRow { group: a.profs[i].group.unwrap_or(0), reason, a: i, b: j, n_matched, n_qc_diff });
    }
    for &(i, j) in &value_pairs {
        let (n_matched, n_qc_diff) = compare_levels(&need[&i], &need[&j], Some(values));
        a.pairs.push(PairRow { group: a.profs[i].group.unwrap_or(0), reason: R_VALUES, a: i, b: j, n_matched, n_qc_diff });
    }
    a.pairs.sort_by_key(|r| (r.group, r.a, r.b));
    Ok(a)
}

/// Pairs of profiles that could hold the same data under keys of their own:
/// the same level count (at least `min_levels`) and up status, within
/// `max_hours` and `max_deg`, not sharing a key, with mean temperature and
/// salinity (and the counts of their valid values) equal, and pressure ranges
/// within the pressure tolerance.
fn value_candidates(profs: &[Prof], o: &ValuesOpts) -> Vec<(usize, usize)> {
    let mut buckets: HashMap<(u64, bool), Vec<usize>> = HashMap::new();
    for (i, p) in profs.iter().enumerate() {
        if p.n_obs as usize >= o.min_levels && p.ts_ms.is_some() && p.lon.is_finite() && p.lat.is_finite() {
            buckets.entry((p.n_obs, p.up)).or_default().push(i);
        }
    }
    let max_ms = (o.max_hours * 3_600_000.0) as i64;
    let pres_ok = |x: f32, y: f32| {
        (!x.is_finite() && !y.is_finite())
            || ((x - y).abs() as f64) <= o.pres_tolerance + o.pres_share * (x.abs().max(y.abs()) as f64)
    };
    let mean_ok = |s1: f64, n1: u32, s2: f64, n2: u32| n1 == n2 && (n1 == 0 || ((s1 - s2) / n1 as f64).abs() <= o.tolerance + 1e-6);
    let mut out = Vec::new();
    for v in buckets.values_mut() {
        v.sort_by_key(|&i| profs[i].ts_ms);
        for x in 0..v.len() {
            let p = &profs[v[x]];
            let t0 = p.ts_ms.unwrap_or(0);
            for &j in &v[x + 1..] {
                let q = &profs[j];
                if q.ts_ms.unwrap_or(0) - t0 > max_ms {
                    break;
                }
                let dlon = (p.lon - q.lon).abs();
                let dlon = dlon.min(360.0 - dlon);
                if dlon > o.max_deg || (p.lat - q.lat).abs() > o.max_deg || p.key == q.key {
                    continue;
                }
                if mean_ok(p.sum_t, p.n_t, q.sum_t, q.n_t)
                    && mean_ok(p.sum_s, p.n_s, q.sum_s, q.n_s)
                    && p.n_t + p.n_s > 0
                    && pres_ok(p.pmin, q.pmin)
                    && pres_ok(p.pmax, q.pmax)
                {
                    let (a, b) = if p.order < q.order { (v[x], j) } else { (j, v[x]) };
                    out.push((a, b));
                }
            }
        }
    }
    out.sort_unstable();
    out
}

/// Whether two records (levels sorted by pressure) are copies of each other:
/// the same number of levels, and at every level the same pressure, and
/// temperature and salinity both missing or within `tol` (a copy stored at
/// lower precision; 0 asks for identical values). QC flags are not compared.
fn same_copy(a: &[Level], b: &[Level], tol: f64) -> bool {
    let same = |x: f32, y: f32| x == y || (x.is_nan() && y.is_nan());
    // The 1e-6 absorbs f32 rounding (34.77 against 34.78 is 0.0100002).
    let close = |x: f32, y: f32| same(x, y) || (tol > 0.0 && ((x - y).abs() as f64) <= tol + 1e-6);
    a.len() == b.len() && a.iter().zip(b).all(|(x, y)| same(x.pres, y.pres) && close(x.temp, y.temp) && close(x.psal, y.psal))
}

/// Whether two profiles (levels sorted by pressure) hold the same data: the same
/// number of levels, and at every level the pressure within the pressure
/// tolerance and temperature and salinity both missing or within `tolerance`.
fn same_values(a: &[Level], b: &[Level], o: &ValuesOpts) -> bool {
    let close = |x: f32, y: f32| (x.is_nan() && y.is_nan()) || ((x - y).abs() as f64) <= o.tolerance + 1e-6;
    a.len() == b.len()
        && a.len() >= o.min_levels
        && a.iter().zip(b).all(|(x, y)| {
            let dp = (x.pres - y.pres).abs() as f64;
            let pres_ok = (x.pres.is_nan() && y.pres.is_nan())
                || dp <= o.pres_tolerance + o.pres_share * (x.pres.abs().max(y.pres.abs()) as f64);
            pres_ok && close(x.temp, y.temp) && close(x.psal, y.psal)
        })
}

/// Match the levels of `b` with those of `a` and count the matched levels whose
/// QC flags differ (temp, psal, pres).
///
/// With `values` (a `values` pair, same level count) the levels match in order.
/// Otherwise (a `record` pair, the same cast at its own pressures) each level of
/// `b` matches the nearest level of `a` in pressure when it is within half of
/// `a`'s median pressure step and the two levels' temperature or salinity are
/// within 0.01 (so a copy stretched or shifted in pressure matches only where it
/// holds the same water).
fn compare_levels(a: &[Level], b: &[Level], values: Option<&ValuesOpts>) -> (u64, [u64; 3]) {
    let mut n = 0u64;
    let mut diff = [0u64; 3];
    let mut count = |x: &Level, y: &Level| {
        n += 1;
        for (d, (qx, qy)) in diff.iter_mut().zip(x.qc.iter().zip(&y.qc)) {
            if qx != qy {
                *d += 1;
            }
        }
    };
    if values.is_some() {
        a.iter().zip(b).for_each(|(x, y)| count(x, y));
        return (n, diff);
    }
    let pa: Vec<f32> = a.iter().map(|l| l.pres).filter(|p| p.is_finite()).collect();
    if pa.is_empty() {
        return (0, diff);
    }
    let mut steps: Vec<f32> = pa.windows(2).map(|w| w[1] - w[0]).filter(|d| *d > 0.0).collect();
    steps.sort_by(|x, y| x.partial_cmp(y).unwrap_or(std::cmp::Ordering::Equal));
    let tol = steps.get(steps.len() / 2).map_or(0.5, |m| 0.5 * m);
    let near = |x: f32, y: f32| x.is_finite() && y.is_finite() && (x - y).abs() <= 0.01;
    for y in b.iter().filter(|l| l.pres.is_finite()) {
        let k = pa.partition_point(|p| *p < y.pres);
        let best = [k.checked_sub(1), (k < pa.len()).then_some(k)]
            .into_iter()
            .flatten()
            .min_by(|&i, &j| (a[i].pres - y.pres).abs().partial_cmp(&(a[j].pres - y.pres).abs()).unwrap_or(std::cmp::Ordering::Equal));
        if let Some(i) = best {
            let x = &a[i];
            if (x.pres - y.pres).abs() <= tol && (near(x.temp, y.temp) || near(x.psal, y.psal)) {
                count(x, y);
            }
        }
    }
    (n, diff)
}

/// Write the pairs TSV: one row per compared pair (`record` and `values`).
pub fn write_pairs(path: &Path, a: &Analysis) -> Result<(), Box<dyn Error>> {
    let mut f = std::io::BufWriter::new(std::fs::File::create(path)?);
    writeln!(
        f,
        "dup_group\treason\tplatform_code_a\tprofile_no_a\tplatform_code_b\tprofile_no_b\tfilename_a\tfilename_b\t\
         profile_timestamp_a\tprofile_timestamp_b\tdt_seconds\tn_obs_a\tn_obs_b\tn_bad_a\tn_bad_b\tkept\tdropped\t\
         n_matched\ttemp_qc_diff\tpsal_qc_diff\tpres_qc_diff"
    )?;
    for r in &a.pairs {
        let (p, q) = (&a.profs[r.a], &a.profs[r.b]);
        let kept = if p.keep { "a" } else if q.keep { "b" } else { "" };
        let dropped = match (p.drop, q.drop) {
            (true, true) => "both",
            (true, false) => "a",
            (false, true) => "b",
            _ => "",
        };
        let dt = match (p.ts_ms, q.ts_ms) {
            (Some(x), Some(y)) => format!("{}", (x - y).abs() as f64 / 1000.0),
            _ => String::new(),
        };
        writeln!(
            f,
            "{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}",
            r.group,
            reason_str(r.reason),
            p.id.0,
            p.id.1,
            q.id.0,
            q.id.1,
            p.filename,
            q.filename,
            crate::upcast::fmt_ts(p.ts_ms),
            crate::upcast::fmt_ts(q.ts_ms),
            dt,
            p.n_obs,
            q.n_obs,
            p.n_bad,
            q.n_bad,
            kept,
            dropped,
            r.n_matched,
            r.n_qc_diff[0],
            r.n_qc_diff[1],
            r.n_qc_diff[2],
        )?;
    }
    f.flush()?;
    Ok(())
}

/// Union-find with path halving.
struct UnionFind(Vec<usize>);

impl UnionFind {
    fn new(n: usize) -> Self {
        UnionFind((0..n).collect())
    }
    fn find(&mut self, mut i: usize) -> usize {
        while self.0[i] != i {
            self.0[i] = self.0[self.0[i]];
            i = self.0[i];
        }
        i
    }
    fn union(&mut self, i: usize, j: usize) {
        let (a, b) = (self.find(i), self.find(j));
        if a != b {
            self.0[a.max(b)] = a.min(b);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lv(p: f32, t: f32, s: f32, q: &str) -> Level {
        Level { pres: p, temp: t, psal: s, qc: [q.as_bytes()[0], q.as_bytes()[1], q.as_bytes()[2]] }
    }

    #[test]
    fn a_copy_has_the_same_pressures_and_values_within_the_tolerance() {
        let a = [lv(1.0, -1.0, 34.77, "111"), lv(2.0, 5.0, f32::NAN, "111")];
        // Stored at lower precision (DESI:2744), flags differ.
        let b = [lv(1.0, -1.0099, 34.7709, "141"), lv(2.0, 5.0, f32::NAN, "111")];
        assert!(same_copy(&a, &b, 0.01));
        assert!(!same_copy(&a, &b, 0.0), "identical values only");
        assert!(same_copy(&a, &a, 0.0));
        // Shifted pressures, a missing value on one side, or a larger difference: not a copy.
        let shifted = [lv(1.01, -1.0, 34.77, "111"), lv(2.0, 5.0, f32::NAN, "111")];
        let missing = [lv(1.0, -1.0, f32::NAN, "111"), lv(2.0, 5.0, f32::NAN, "111")];
        let far = [lv(1.0, -1.02, 34.77, "111"), lv(2.0, 5.0, f32::NAN, "111")];
        for x in [&shifted, &missing, &far] {
            assert!(!same_copy(&a, x, 0.01));
        }
    }

        #[test]
    fn same_values_tolerates_depth_converted_pressures() {
        let o = ValuesOpts::default();
        let a: Vec<Level> = (0..6).map(|i| lv(i as f32 * 3.0 + 0.2, 5.0 + i as f32, 25.0, "111")).collect();
        let b: Vec<Level> = a.iter().map(|l| lv(l.pres * 0.998, l.temp + 0.004, l.psal, "111")).collect();
        assert!(same_values(&a, &b, &o));
        let c: Vec<Level> = a.iter().map(|l| lv(l.pres, l.temp + 0.02, l.psal, "111")).collect();
        assert!(!same_values(&a, &c, &o));
        assert!(!same_values(&a[..4], &b[..4], &o), "fewer than min_levels");
    }

    #[test]
    fn record_levels_match_by_nearest_pressure_and_count_qc_differences() {
        let a: Vec<Level> = (0..10).map(|i| lv(i as f32, 10.0 - i as f32 * 0.1, 35.0, "111")).collect();
        // The same cast 0.003 dbar off, salinity flagged 4 everywhere.
        let b: Vec<Level> = a.iter().map(|l| lv(l.pres + 0.003, l.temp, l.psal, "141")).collect();
        let (n, d) = compare_levels(&a, &b, None);
        assert_eq!(n, 10);
        assert_eq!(d, [0, 10, 0]);
        // Another water mass at the same pressures does not match.
        let c: Vec<Level> = a.iter().map(|l| lv(l.pres, l.temp + 1.0, l.psal + 1.0, "111")).collect();
        assert_eq!(compare_levels(&a, &c, None).0, 0);
    }

    #[test]
    fn reason_names_join_in_order() {
        assert_eq!(reason_str(R_VALUES | R_RECORD), "record+values");
        assert_eq!(reason_str(R_COPY | R_RECORD | R_KEY), "copy+record+key");
        assert_eq!(reason_str(0), "");
    }
}
