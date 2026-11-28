//! Keep the downcast of full down-and-up CTD casts (`concat convert --upcast`).
//!
//! `concat convert` joins the records of one platform, time and position into one
//! profile and sorts it by pressure. For a full cast, a downcast to depth and an
//! upcast back to the surface, that sort interleaves the two passes. This module
//! runs before the sort and drops the upcast, so the profile is the downcast
//! alone. Everything else is left for the sort as before.
//!
//! A **record** is one `(filename, platform_code, profile_no)` of the per-file
//! input, read in stored row order. A **group** is the set of records that share
//! `(filename, platform_code, profile_timestamp, longitude, latitude)`: the
//! records `concat` would join, kept apart by file. Only levels with a finite
//! pressure enter the classification.
//!
//! For a record with deepest level at index `k` (the first one, on ties) and
//! pressure span `pres_max - pres_min`, with `L = min_upcast_levels`,
//! `R = min_upcast_rise` and `D = min_upcast_dbar`:
//!
//! - the **rise** is how far the levels after `k` come back up: `pres_max` minus
//!   the shallowest of them; the **descent** is how far the levels before `k` go
//!   down to it: `pres_max` minus the shallowest of them;
//! - the **tail** (levels after `k`) is an upcast when it has at least `L`
//!   levels and its rise is at least `R × span` and at least `D` dbar;
//! - the **head** (levels before `k`) is a downcast when it has at least `L`
//!   levels and its descent is at least `R × span` and at least `D` dbar.
//!
//! A record is a **full cast** when its head is a downcast and its tail an
//! upcast: the levels after `k` are dropped. Otherwise it is **down** when its
//! tail is not an upcast (the deepest level is at or near the end) and it starts
//! shallower than its deepest level, and **up** when its head is not a downcast
//! (the deepest level is at or near the start) and it ends shallower than its
//! deepest level. A short record that fits both (too few levels on either side
//! of the deepest one) is neither.
//! A trimmed full cast counts as down. A group with at least one down and one up
//! record is a **split cast**: its up records are dropped whole. A group with up
//! records and no down record keeps them (they are the only copy) and is counted
//! as `up_only`. Everything else is untouched.
//!
//! Every record the step looks at (every record with levels after its deepest,
//! and every record of a group with an up record) gets a [`MeasureRow`] with the
//! measures above, its class and its outcome, so the thresholds can be checked
//! against the distributions (`<prefix>.measures.tsv`).

use std::collections::{BTreeMap, HashMap};
use std::error::Error;
use std::ffi::OsString;
use std::io::Write;
use std::path::{Path, PathBuf};

use chrono::DateTime;
use polars::prelude::*;

/// What `concat convert` does with the upcast of a full cast.
#[derive(Copy, Clone, Debug, PartialEq, Eq, clap::ValueEnum)]
pub enum UpcastMode {
    /// Keep the downcast, drop the upcast (default).
    Drop,
    /// Keep both passes and sort them together by pressure (ctddump <= 0.37.2).
    Keep,
}

impl UpcastMode {
    pub fn as_str(self) -> &'static str {
        match self {
            UpcastMode::Drop => "drop",
            UpcastMode::Keep => "keep",
        }
    }
}

/// Default for `min_upcast_levels`.
pub const DEFAULT_MIN_LEVELS: usize = 5;
/// Default for `min_upcast_rise`.
pub const DEFAULT_MIN_RISE: f64 = 0.5;
/// Default for `min_upcast_dbar`.
pub const DEFAULT_MIN_DBAR: f64 = 5.0;

/// Upcast detection settings.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct UpcastConfig {
    pub mode: UpcastMode,
    /// Fewest levels a pass needs to count as a downcast or an upcast.
    pub min_levels: usize,
    /// Smallest rise (or descent) of a pass, as a fraction of the record's span.
    pub min_rise: f64,
    /// Smallest rise (or descent) of a pass, in dbar.
    pub min_dbar: f64,
}

impl Default for UpcastConfig {
    fn default() -> Self {
        UpcastConfig {
            mode: UpcastMode::Drop,
            min_levels: DEFAULT_MIN_LEVELS,
            min_rise: DEFAULT_MIN_RISE,
            min_dbar: DEFAULT_MIN_DBAR,
        }
    }
}

/// The shape of one record's stored pressures.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shape {
    /// A downcast and an upcast in one record; keep levels `0..=k` (indices into
    /// the finite pressures).
    FullCast { k: usize },
    /// Deepest level at or near the end, starting shallower than it.
    Down,
    /// Deepest level at or near the start, ending shallower than it.
    Up,
    /// Anything else (constant, too short, or neither pattern).
    Other,
}

/// The measures the rule uses for one record (finite pressures, stored order).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Measures {
    /// Levels with a finite pressure.
    pub n: usize,
    /// Index of the deepest level (the first one, on ties), into those levels.
    pub k: usize,
    /// Levels after the deepest one.
    pub n_after: usize,
    pub first: f32,
    pub last: f32,
    pub min: f32,
    pub max: f32,
    /// `max` minus the shallowest level before `k` (0 when there is none), dbar.
    pub descent: f64,
    /// `max` minus the shallowest level after `k` (0 when there is none), dbar.
    pub rise: f64,
    pub shape: Shape,
}

impl Measures {
    pub fn span(&self) -> f64 {
        self.max as f64 - self.min as f64
    }
    /// Descent as a share of the span (NaN for a constant record).
    pub fn descent_share(&self) -> f64 {
        if self.span() > 0.0 { self.descent / self.span() } else { f64::NAN }
    }
    /// Rise as a share of the span (NaN for a constant record).
    pub fn rise_share(&self) -> f64 {
        if self.span() > 0.0 { self.rise / self.span() } else { f64::NAN }
    }
    /// `down`, `up`, `full` (a full cast in one record) or `neither`.
    pub fn class(&self) -> &'static str {
        match self.shape {
            Shape::FullCast { .. } => "full",
            Shape::Down => "down",
            Shape::Up => "up",
            Shape::Other => "neither",
        }
    }
}

/// Measure and classify a record from its finite pressures in stored order.
/// `None` for a record without any.
pub fn measure(pres: &[f32], cfg: &UpcastConfig) -> Option<Measures> {
    let n = pres.len();
    if n == 0 {
        return None;
    }
    let (mut k, mut pmax, mut pmin) = (0usize, pres[0], pres[0]);
    for (i, &v) in pres.iter().enumerate() {
        if v > pmax {
            pmax = v;
            k = i;
        }
        pmin = pmin.min(v);
    }
    let shallowest = |s: &[f32]| s.iter().copied().fold(f32::INFINITY, f32::min);
    let descent = if k > 0 { pmax as f64 - shallowest(&pres[..k]) as f64 } else { 0.0 };
    let rise = if k + 1 < n { pmax as f64 - shallowest(&pres[k + 1..]) as f64 } else { 0.0 };
    let mut m = Measures {
        n,
        k,
        n_after: n - 1 - k,
        first: pres[0],
        last: pres[n - 1],
        min: pmin,
        max: pmax,
        descent,
        rise,
        shape: Shape::Other,
    };
    let span = m.span();
    if span <= 0.0 {
        return Some(m);
    }
    let need = (cfg.min_rise * span).max(cfg.min_dbar);
    let tail_up = m.n_after >= cfg.min_levels && rise >= need;
    let head_down = k >= cfg.min_levels && descent >= need;
    m.shape = if head_down && tail_up {
        Shape::FullCast { k }
    } else {
        let down = !tail_up && pres[0] < pmax;
        let up = !head_down && pres[n - 1] < pmax;
        match (down, up) {
            (true, false) => Shape::Down,
            (false, true) => Shape::Up,
            // Neither, or a short record that fits both (deepest in the middle,
            // too few levels on either side to tell): leave it alone.
            _ => Shape::Other,
        }
    };
    Some(m)
}

/// Classify a record from its finite pressures in stored order.
pub fn classify(pres: &[f32], cfg: &UpcastConfig) -> Shape {
    measure(pres, cfg).map_or(Shape::Other, |m| m.shape)
}

/// How a handled cast was classified.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum CastCase {
    /// A full cast in one record: its upcast levels were dropped.
    OneRecord,
    /// A downcast and an upcast in separate records: the up records were dropped.
    SplitRecords,
    /// Up records only: kept and sorted as before.
    UpOnly,
}

impl CastCase {
    pub fn as_str(self) -> &'static str {
        match self {
            CastCase::OneRecord => "one_record",
            CastCase::SplitRecords => "split_records",
            CastCase::UpOnly => "up_only",
        }
    }
}

/// One handled cast (one group), for the profiles TSV.
#[derive(Debug, Clone)]
pub struct CastRow {
    pub filename: String,
    pub platform_code: String,
    /// Every record of the group, in input order.
    pub profile_nos: Vec<u32>,
    /// Records dropped whole (the up records of a split cast).
    pub dropped_profile_nos: Vec<u32>,
    pub ts_ms: Option<i64>,
    pub lon: f64,
    pub lat: f64,
    pub case: CastCase,
    pub n_kept: u64,
    pub n_dropped: u64,
    /// Pressure range of the kept levels (finite pressures only).
    pub pres_min: f32,
    pub pres_max: f32,
    /// Deepest pressure of the cast, over all its records.
    pub pres_deepest: f32,
    /// Rise of the upcast record (the trimmed record of a full cast, or the up
    /// record with the largest rise), in dbar and as a share of its span.
    pub rise_dbar: f64,
    pub rise_share: f64,
}

/// What the step did to one record.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    /// Left alone: sorted as before.
    Sorted,
    /// A full cast in one record: the levels after the deepest were dropped.
    Trimmed,
    /// An up record of a split cast: dropped whole.
    Dropped,
    /// A down record of a split cast: kept.
    KeptDown,
    /// An up record of a group without a down record: kept.
    KeptUpOnly,
}

impl Outcome {
    pub fn as_str(self) -> &'static str {
        match self {
            Outcome::Sorted => "sorted",
            Outcome::Trimmed => "trimmed",
            Outcome::Dropped => "dropped",
            Outcome::KeptDown => "kept_down",
            Outcome::KeptUpOnly => "kept_up_only",
        }
    }
}

/// The measures of one record the step looked at, for the measures TSV.
#[derive(Debug, Clone)]
pub struct MeasureRow {
    pub filename: String,
    pub platform_code: String,
    pub profile_no: u32,
    pub ts_ms: Option<i64>,
    pub lon: f64,
    pub lat: f64,
    /// Stored rows of the record (after the missing-pressure filter, when on).
    pub n_obs: usize,
    pub m: Measures,
    pub outcome: Outcome,
}

/// Everything the step found: the casts handled and the records looked at.
#[derive(Debug, Default)]
pub struct Found {
    pub casts: Vec<CastRow>,
    pub measures: Vec<MeasureRow>,
}

impl Found {
    pub fn extend(&mut self, o: Found) {
        self.casts.extend(o.casts);
        self.measures.extend(o.measures);
    }
}

/// Rows of one record, in stored order.
struct Record {
    profile_no: u32,
    rows: Vec<usize>,
}

/// Detect full casts in `df` (one or more whole platforms, rows in stored order)
/// and drop their upcasts. Returns the filtered frame, one [`CastRow`] per
/// handled cast and one [`MeasureRow`] per record looked at. With
/// [`UpcastMode::Keep`], returns `df` unchanged and nothing found.
pub fn apply(df: DataFrame, cfg: &UpcastConfig) -> Result<(DataFrame, Found), Box<dyn Error>> {
    if cfg.mode == UpcastMode::Keep || df.height() == 0 {
        return Ok((df, Found::default()));
    }
    let h = df.height();
    let fname_s = match df.column("filename") {
        Ok(c) => c.cast(&DataType::String)?,
        Err(_) => Series::new("filename".into(), vec![""; h]),
    };
    let fname = fname_s.str()?;
    let pc_s = df.column("platform_code")?.cast(&DataType::String)?;
    let pc = pc_s.str()?;
    let pn_s = df.column("profile_no")?.cast(&DataType::UInt32)?;
    let pn = pn_s.u32()?;
    let ts_s = df.column("profile_timestamp")?.cast(&DataType::Int64)?;
    let ts = ts_s.i64()?;
    let lon_s = df.column("longitude")?.cast(&DataType::Float64)?;
    let lon = lon_s.f64()?;
    let lat_s = df.column("latitude")?.cast(&DataType::Float64)?;
    let lat = lat_s.f64()?;
    let pres_s = df.column("pres")?.cast(&DataType::Float32)?;
    let pres = pres_s.f32()?;

    // Group key -> records (in first-seen order); record key -> index.
    type GroupKey = (String, String, Option<i64>, u64, u64);
    let mut groups: Vec<(GroupKey, Vec<Record>)> = Vec::new();
    let mut group_index: HashMap<GroupKey, usize> = HashMap::new();
    let mut record_index: HashMap<(String, String, u32), (usize, usize)> = HashMap::new();
    let mut last: Option<(usize, usize)> = None;
    for i in 0..h {
        let (f, p, n) = (fname.get(i).unwrap_or(""), pc.get(i).unwrap_or(""), pn.get(i).unwrap_or(0));
        // Rows of a record are normally contiguous: reuse the last one.
        let at = match last {
            Some((g, r)) if groups[g].1[r].profile_no == n && groups[g].0 .1 == p && groups[g].0 .0 == f => (g, r),
            _ => *record_index.entry((f.to_string(), p.to_string(), n)).or_insert_with(|| {
                let key: GroupKey = (
                    f.to_string(),
                    p.to_string(),
                    ts.get(i),
                    lon.get(i).unwrap_or(f64::NAN).to_bits(),
                    lat.get(i).unwrap_or(f64::NAN).to_bits(),
                );
                let g = *group_index.entry(key.clone()).or_insert_with(|| {
                    groups.push((key, Vec::new()));
                    groups.len() - 1
                });
                groups[g].1.push(Record { profile_no: n, rows: Vec::new() });
                (g, groups[g].1.len() - 1)
            }),
        };
        last = Some(at);
        groups[at.0].1[at.1].rows.push(i);
    }

    let mut keep = vec![true; h];
    let mut found = Found::default();
    for ((f, p, t, lo, la), records) in &groups {
        // Measure each record; trim full casts. A trimmed full cast counts as down.
        let mut ms: Vec<Option<Measures>> = Vec::with_capacity(records.len());
        let mut shapes = Vec::with_capacity(records.len());
        let mut outcomes = vec![Outcome::Sorted; records.len()];
        let mut trimmed = false;
        let mut n_dropped = 0u64;
        for (j, rec) in records.iter().enumerate() {
            let finite: Vec<(usize, f32)> = rec
                .rows
                .iter()
                .filter_map(|&r| pres.get(r).filter(|v| v.is_finite()).map(|v| (r, v)))
                .collect();
            let vals: Vec<f32> = finite.iter().map(|&(_, v)| v).collect();
            let m = measure(&vals, cfg);
            let shape = m.map_or(Shape::Other, |m| m.shape);
            if let Shape::FullCast { k } = shape {
                // Drop every stored row after the deepest level (missing
                // pressures there too, when they were kept).
                let cut = finite[k].0;
                for &r in rec.rows.iter().filter(|&&r| r > cut) {
                    keep[r] = false;
                    n_dropped += 1;
                }
                trimmed = true;
                outcomes[j] = Outcome::Trimmed;
                shapes.push(Shape::Down);
            } else {
                shapes.push(shape);
            }
            ms.push(m);
        }
        let n_down = shapes.iter().filter(|s| **s == Shape::Down).count();
        let n_up = shapes.iter().filter(|s| **s == Shape::Up).count();
        let mut dropped_profile_nos = Vec::new();
        let case = if n_down > 0 && n_up > 0 {
            for (j, (rec, s)) in records.iter().zip(&shapes).enumerate() {
                if *s == Shape::Up {
                    for &r in &rec.rows {
                        keep[r] = false;
                    }
                    n_dropped += rec.rows.len() as u64;
                    dropped_profile_nos.push(rec.profile_no);
                    outcomes[j] = Outcome::Dropped;
                } else if *s == Shape::Down && outcomes[j] == Outcome::Sorted {
                    outcomes[j] = Outcome::KeptDown;
                }
            }
            Some(CastCase::SplitRecords)
        } else if trimmed {
            Some(CastCase::OneRecord)
        } else if n_up > 0 {
            for (j, s) in shapes.iter().enumerate() {
                if *s == Shape::Up {
                    outcomes[j] = Outcome::KeptUpOnly;
                }
            }
            Some(CastCase::UpOnly)
        } else {
            None
        };

        // The records looked at: levels after the deepest, or a group with an
        // up record.
        let lon_v = f64::from_bits(*lo);
        let lat_v = f64::from_bits(*la);
        for (j, rec) in records.iter().enumerate() {
            let Some(m) = ms[j] else { continue };
            if m.n_after == 0 && n_up == 0 {
                continue;
            }
            found.measures.push(MeasureRow {
                filename: f.clone(),
                platform_code: p.clone(),
                profile_no: rec.profile_no,
                ts_ms: *t,
                lon: lon_v,
                lat: lat_v,
                n_obs: rec.rows.len(),
                m,
                outcome: outcomes[j],
            });
        }

        let Some(case) = case else { continue };
        let (mut n_kept, mut pmin, mut pmax) = (0u64, f32::INFINITY, f32::NEG_INFINITY);
        for rec in records {
            for &r in rec.rows.iter().filter(|&&r| keep[r]) {
                n_kept += 1;
                if let Some(v) = pres.get(r).filter(|v| v.is_finite()) {
                    pmin = pmin.min(v);
                    pmax = pmax.max(v);
                }
            }
        }
        // The upcast record: the trimmed record(s) of a full cast, or the up
        // records; the one that rises most.
        let upcast = ms
            .iter()
            .zip(&outcomes)
            .filter(|(_, o)| matches!(o, Outcome::Trimmed | Outcome::Dropped | Outcome::KeptUpOnly))
            .filter_map(|(m, _)| *m)
            .max_by(|a, b| a.rise.partial_cmp(&b.rise).unwrap_or(std::cmp::Ordering::Equal));
        found.casts.push(CastRow {
            filename: f.clone(),
            platform_code: p.clone(),
            profile_nos: records.iter().map(|r| r.profile_no).collect(),
            dropped_profile_nos,
            ts_ms: *t,
            lon: lon_v,
            lat: lat_v,
            case,
            n_kept,
            n_dropped,
            pres_min: pmin,
            pres_max: pmax,
            pres_deepest: ms.iter().filter_map(|m| m.map(|m| m.max)).fold(f32::NEG_INFINITY, f32::max),
            rise_dbar: upcast.map_or(f64::NAN, |m| m.rise),
            rise_share: upcast.map_or(f64::NAN, |m| m.rise_share()),
        });
    }

    if keep.iter().all(|&k| k) {
        return Ok((df, found));
    }
    let mask = BooleanChunked::from_slice("keep".into(), &keep);
    Ok((df.filter(&mask)?, found))
}

// ── Reports ──────────────────────────────────────────────────────────────────

/// Per-platform counts for the platforms TSV.
#[derive(Default)]
struct PlatAgg {
    files: std::collections::BTreeSet<String>,
    n_one_record: u64,
    n_split_records: u64,
    n_up_only: u64,
    n_records_dropped: u64,
    n_levels_dropped: u64,
    first: Option<i64>,
    last: Option<i64>,
}

fn with_suffix(prefix: &Path, suffix: &str) -> PathBuf {
    let mut s: OsString = prefix.as_os_str().to_owned();
    s.push(suffix);
    PathBuf::from(s)
}

fn fmt_ts(ts_ms: Option<i64>) -> String {
    ts_ms.and_then(DateTime::from_timestamp_millis).map(|dt| dt.naive_utc().to_string()).unwrap_or_default()
}

fn fmt_date(ts_ms: Option<i64>) -> String {
    ts_ms
        .and_then(DateTime::from_timestamp_millis)
        .map(|dt| dt.format("%Y-%m-%d").to_string())
        .unwrap_or_default()
}

fn join_u32(v: &[u32]) -> String {
    v.iter().map(|n| n.to_string()).collect::<Vec<_>>().join(",")
}

fn create(path: &Path) -> Result<std::io::BufWriter<std::fs::File>, Box<dyn Error>> {
    Ok(std::io::BufWriter::new(
        std::fs::File::create(path).map_err(|e| format!("Cannot create {}: {}", path.display(), e))?,
    ))
}

/// Format a share or dbar value: 4 decimals, empty for NaN.
fn fmt_f(v: f64) -> String {
    if v.is_finite() { format!("{v:.4}") } else { String::new() }
}

/// Write `<prefix>.summary.tsv`, `.profiles.tsv`, `.platforms.tsv` and
/// `.measures.tsv`. The rows may be in any order; casts are written sorted by
/// platform, file, time and first record, measures by platform, file and record.
pub fn write_reports(prefix: &Path, cfg: &UpcastConfig, found: &mut Found) -> Result<(), Box<dyn Error>> {
    let rows = &mut found.casts;
    if let Some(parent) = prefix.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)
                .map_err(|e| format!("Cannot create report directory {}: {}", parent.display(), e))?;
        }
    }
    rows.sort_by(|a, b| {
        (&a.platform_code, &a.filename, a.ts_ms, a.profile_nos.first())
            .cmp(&(&b.platform_code, &b.filename, b.ts_ms, b.profile_nos.first()))
    });

    let mut f = create(&with_suffix(prefix, ".profiles.tsv"))?;
    writeln!(
        f,
        "filename\tplatform_code\tprofile_no\tprofile_no_dropped\tprofile_timestamp\tlongitude\tlatitude\t\
         case\tn_kept\tn_dropped\tpres_min_kept\tpres_max_kept\tpres_deepest\trise_dbar\trise_share"
    )?;
    for r in rows.iter() {
        writeln!(
            f,
            "{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}",
            r.filename,
            r.platform_code,
            join_u32(&r.profile_nos),
            join_u32(&r.dropped_profile_nos),
            fmt_ts(r.ts_ms),
            r.lon,
            r.lat,
            r.case.as_str(),
            r.n_kept,
            r.n_dropped,
            r.pres_min,
            r.pres_max,
            r.pres_deepest,
            fmt_f(r.rise_dbar),
            fmt_f(r.rise_share),
        )?;
    }
    f.flush()?;

    let ms = &mut found.measures;
    ms.sort_by(|a, b| (&a.platform_code, &a.filename, a.profile_no).cmp(&(&b.platform_code, &b.filename, b.profile_no)));
    let mut f = create(&with_suffix(prefix, ".measures.tsv"))?;
    writeln!(
        f,
        "filename\tplatform_code\tprofile_no\tprofile_timestamp\tlongitude\tlatitude\tn_obs\tn_pres\t\
         pres_first\tpres_last\tpres_min\tpres_max\tdeepest_index\tn_after\tdescent_dbar\tdescent_share\t\
         rise_dbar\trise_share\tclass\toutcome"
    )?;
    for r in ms.iter() {
        let m = &r.m;
        writeln!(
            f,
            "{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}",
            r.filename,
            r.platform_code,
            r.profile_no,
            fmt_ts(r.ts_ms),
            r.lon,
            r.lat,
            r.n_obs,
            m.n,
            m.first,
            m.last,
            m.min,
            m.max,
            m.k,
            m.n_after,
            fmt_f(m.descent),
            fmt_f(m.descent_share()),
            fmt_f(m.rise),
            fmt_f(m.rise_share()),
            m.class(),
            r.outcome.as_str(),
        )?;
    }
    f.flush()?;
    let rows = &found.casts;

    let mut plats: BTreeMap<String, PlatAgg> = BTreeMap::new();
    for r in rows.iter() {
        let a = plats.entry(r.platform_code.clone()).or_default();
        a.files.insert(r.filename.clone());
        match r.case {
            CastCase::OneRecord => a.n_one_record += 1,
            CastCase::SplitRecords => a.n_split_records += 1,
            CastCase::UpOnly => a.n_up_only += 1,
        }
        a.n_records_dropped += r.dropped_profile_nos.len() as u64;
        a.n_levels_dropped += r.n_dropped;
        if let Some(t) = r.ts_ms {
            a.first = Some(a.first.map_or(t, |x| x.min(t)));
            a.last = Some(a.last.map_or(t, |x| x.max(t)));
        }
    }
    let mut f = create(&with_suffix(prefix, ".platforms.tsv"))?;
    writeln!(
        f,
        "platform_code\tn_files\tn_one_record\tn_split_records\tn_up_only\tn_records_dropped\tn_levels_dropped\tfirst_date\tlast_date"
    )?;
    for (code, a) in &plats {
        writeln!(
            f,
            "{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}",
            code,
            a.files.len(),
            a.n_one_record,
            a.n_split_records,
            a.n_up_only,
            a.n_records_dropped,
            a.n_levels_dropped,
            fmt_date(a.first),
            fmt_date(a.last),
        )?;
    }
    f.flush()?;

    let count = |c: CastCase| rows.iter().filter(|r| r.case == c).count();
    let files: std::collections::BTreeSet<&str> = rows.iter().map(|r| r.filename.as_str()).collect();
    let mut f = create(&with_suffix(prefix, ".summary.tsv"))?;
    writeln!(
        f,
        "upcast\tmin_upcast_levels\tmin_upcast_rise\tmin_upcast_dbar\tn_one_record\tn_split_records\tn_up_only\t\
         n_records_dropped\tn_levels_dropped\tn_platforms\tn_files"
    )?;
    writeln!(
        f,
        "{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}",
        cfg.mode.as_str(),
        cfg.min_levels,
        cfg.min_rise,
        cfg.min_dbar,
        count(CastCase::OneRecord),
        count(CastCase::SplitRecords),
        count(CastCase::UpOnly),
        rows.iter().map(|r| r.dropped_profile_nos.len() as u64).sum::<u64>(),
        rows.iter().map(|r| r.n_dropped).sum::<u64>(),
        plats.len(),
        files.len(),
    )?;
    f.flush()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cfg() -> UpcastConfig {
        UpcastConfig::default()
    }

    fn ramp(a: f32, b: f32, n: usize) -> Vec<f32> {
        (0..n).map(|i| a + (b - a) * i as f32 / (n - 1) as f32).collect()
    }

    #[test]
    fn full_cast_keeps_down_to_deepest() {
        let mut p = ramp(2.0, 277.0, 200);
        p.extend(ramp(270.0, 10.0, 100));
        assert_eq!(classify(&p, &cfg()), Shape::FullCast { k: 199 });
    }

    #[test]
    fn heave_steps_stay_down() {
        let mut p = ramp(1.0, 100.0, 100);
        p[40] = p[38]; // small step back
        p[70] = p[65];
        assert_eq!(classify(&p, &cfg()), Shape::Down);
    }

    #[test]
    fn stray_last_level_is_down() {
        let mut p = ramp(1.4, 52.7, 50);
        p.push(1.0);
        assert_eq!(classify(&p, &cfg()), Shape::Down);
    }

    #[test]
    fn bottom_up_is_up() {
        assert_eq!(classify(&ramp(300.0, 5.0, 80), &cfg()), Shape::Up);
    }

    #[test]
    fn short_upcast_below_min_levels() {
        // 5 -> 200 -> 20 in 6 levels: tail of 3 levels.
        let p = [5.0, 70.0, 200.0, 120.0, 60.0, 20.0];
        assert_eq!(classify(&p, &cfg()), Shape::Other);
        let lax = UpcastConfig { min_levels: 2, ..cfg() };
        assert_eq!(classify(&p, &lax), Shape::FullCast { k: 2 });
    }

    #[test]
    fn small_rise_is_not_upcast() {
        let mut p = ramp(0.0, 100.0, 100);
        p.extend(ramp(99.0, 80.0, 10)); // rises 20 % of the span
        assert_eq!(classify(&p, &cfg()), Shape::Down);
        let lax = UpcastConfig { min_rise: 0.1, ..cfg() };
        assert_eq!(classify(&p, &lax), Shape::FullCast { k: 99 });
    }

    #[test]
    fn dbar_floor_stops_shallow_heave() {
        // 1 to 4 dbar and back to 1.5: rises 83 % of a 3 dbar span, under 5 dbar.
        let mut p = ramp(1.0, 4.0, 20);
        p.extend(ramp(3.8, 1.5, 10));
        assert_eq!(classify(&p, &cfg()), Shape::Other);
        let lax = UpcastConfig { min_dbar: 2.0, ..cfg() };
        assert_eq!(classify(&p, &lax), Shape::FullCast { k: 19 });
    }

    #[test]
    fn measures_of_a_full_cast() {
        let mut p = ramp(2.0, 102.0, 51);
        p.extend(ramp(92.0, 12.0, 9));
        let m = measure(&p, &cfg()).unwrap();
        assert_eq!((m.n, m.k, m.n_after), (60, 50, 9));
        assert!((m.descent - 100.0).abs() < 1e-3 && (m.rise - 90.0).abs() < 1e-3);
        assert!((m.rise_share() - 0.9).abs() < 1e-6);
        assert_eq!(m.class(), "full");
    }

    #[test]
    fn constant_and_single_are_other() {
        assert_eq!(classify(&[5.0], &cfg()), Shape::Other);
        assert_eq!(classify(&[5.0, 5.0, 5.0], &cfg()), Shape::Other);
    }
}
