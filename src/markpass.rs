//! `markpass`: mark every profile of a merged file `down`, `up` or `mixed`, and
//! remove the columns `markpres` added. With `--upcast drop` (and as
//! `droppres`), first drop the upcasts `markpres` separated, as ctddump 0.38 to
//! 0.40 did.
//!
//! The input is a merged (and usually cleaned) Parquet file whose per-file
//! sources went through `markpres`. `concat convert` keyed on `src_pass`, so an
//! upcast `markpres` separated is a profile of its own. Each profile gets:
//!
//! - [`passes::COL_CAST_PASS`]: `up` when every row is an upcast row
//!   (`src_pass = up`), `mixed` when one of the three tests of [`crate::passes`]
//!   finds two or more passes in it, `down` otherwise;
//! - [`passes::COL_MIXED_BY`]: the tests that found a `mixed` profile.
//!
//! Test 1 (`stored`) was run by `markpres` on the stored order: a profile is
//! mixed by it when one of its rows is `src_pass = mixed`, or `whole` (a cast
//! kept whole; in drop mode only when it kept its upcast, outcome
//! `kept_whole`). Tests 2 and 3 run here, on the rows in file order: `concat`
//! sorted each profile by pressure.
//!
//! The rows of a profile must be contiguous, as `concat` writes them and the
//! row filters keep them. The reports count what this file still holds: after
//! `filter` and `dropqc`, inside the region box.
//!
//! Three streaming passes keep memory bounded: pass 1 reads the columns the
//! tests need and decides each profile (one profile's levels in memory at a
//! time); pass 1b (cast report only) reads the rows of the handled casts; pass 2
//! copies the rows with the marks.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::error::Error;
use std::io::Write;
use std::path::{Path, PathBuf};

use polars::prelude::*;

use crate::convert::common;
use crate::passes::{self, RepeatConfig, ZigzagConfig};
use crate::upcast::{self, CastCase, Found, GroupMeta, Outcome, Pass, RecInfo, UpcastConfig};

/// What `markpass` does with the upcasts `markpres` separated.
#[derive(Copy, Clone, Debug, PartialEq, Eq, clap::ValueEnum)]
pub enum UpcastAction {
    /// Keep them, as `up` profiles (default).
    Keep,
    /// Drop them (ctddump 0.38 to 0.40).
    Drop,
}

impl UpcastAction {
    pub fn as_str(self) -> &'static str {
        match self {
            UpcastAction::Keep => "keep",
            UpcastAction::Drop => "drop",
        }
    }
}

/// Options for [`run`].
#[derive(Debug, Clone)]
pub struct Opts {
    pub upcast: UpcastAction,
    pub repeat: RepeatConfig,
    pub zigzag: ZigzagConfig,
    /// The casts counted in this file (as `droppres --report` in 0.38 to 0.40).
    pub report: Option<PathBuf>,
    /// The marks: `<prefix>.summary.tsv`, `.platforms.tsv`, `.profiles.tsv`.
    pub pass_report: Option<PathBuf>,
}

impl Default for Opts {
    fn default() -> Self {
        Opts {
            upcast: UpcastAction::Keep,
            repeat: RepeatConfig::default(),
            zigzag: ZigzagConfig::default(),
            report: None,
            pass_report: None,
        }
    }
}

/// What [`run`] did.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Stats {
    pub n_rows: u64,
    pub n_dropped: u64,
    /// Casts counted for the cast report (0 without it).
    pub n_casts: u64,
    pub n_profiles: u64,
    pub n_down: u64,
    pub n_up: u64,
    pub n_mixed: u64,
    /// Mixed profiles by test (a profile can count under several).
    pub n_stored: u64,
    pub n_repeat: u64,
    pub n_zigzag: u64,
}

/// Bits of a profile's mark: which tests found it.
const BY_STORED: u8 = 1;
const BY_REPEAT: u8 = 2;
const BY_ZIGZAG: u8 = 4;
/// Set when every row of the profile is an upcast row.
const IS_UP: u8 = 8;

/// [`passes::COL_MIXED_BY`] for each combination of the three test bits.
const MIXED_BY: [&str; 8] =
    ["", "stored", "repeat", "stored+repeat", "zigzag", "stored+zigzag", "repeat+zigzag", "stored+repeat+zigzag"];

/// `cast_pass` and `mixed_by` of a mark.
fn mark_strs(m: u8) -> (&'static str, &'static str) {
    let tests = m & 7;
    if tests != 0 {
        (passes::PASS_MIXED, MIXED_BY[tests as usize])
    } else if m & IS_UP != 0 {
        (passes::PASS_UP, "")
    } else {
        (passes::PASS_DOWN, "")
    }
}

/// One record of a handled cast: its outcome and its rows as
/// `(src_observation_no, pres, is_upcast)`.
struct RecAcc {
    outcome: Outcome,
    rows: Vec<(u32, Option<f32>, bool)>,
}

/// One profile's rows, gathered in pass 1.
struct ProfAcc {
    platform_code: String,
    profile_no: u32,
    ts_ms: Option<i64>,
    lon: f64,
    lat: f64,
    n_obs: u64,
    pres_min: f32,
    pres_max: f32,
    files: BTreeSet<String>,
    src_profile_nos: BTreeSet<u32>,
    directions: BTreeSet<String>,
    all_up: bool,
    stored: bool,
    /// Pressure and value of the levels with both finite, in row order.
    temp: (Vec<f64>, Vec<f64>),
    psal: (Vec<f64>, Vec<f64>),
}

/// An `up` or `mixed` profile, for the profiles TSV.
struct ProfRow {
    platform_code: String,
    profile_no: u32,
    ts_ms: Option<i64>,
    lon: f64,
    lat: f64,
    mark: u8,
    n_obs: u64,
    pres_min: f32,
    pres_max: f32,
    files: String,
    src_profile_nos: String,
    directions: String,
    n_temp: usize,
    n_repeat: usize,
    zz_temp: passes::Zigzag,
    zz_psal: passes::Zigzag,
}

/// Per-platform counts: profiles, down, up, mixed, stored, repeat, zigzag.
type PlatCounts = [u64; 7];

/// Decide one profile, record it, and add its report row.
fn finish(
    a: ProfAcc,
    opts: &Opts,
    marks: &mut HashMap<(String, u32), u8>,
    rows: &mut Vec<ProfRow>,
    plats: &mut BTreeMap<String, PlatCounts>,
) {
    let mut m = 0u8;
    if a.stored {
        m |= BY_STORED;
    }
    // n_repeat is reported for every profile; an up profile is marked by it
    // only with `repeat.up` (see the passes module docs).
    let n_repeat = passes::repeats(&a.temp.0, &a.temp.1, &opts.repeat);
    if (opts.repeat.up || !a.all_up) && passes::repeat_marked(n_repeat, a.temp.1.len(), &opts.repeat) {
        m |= BY_REPEAT;
    }
    let zz = |(p, x): &(Vec<f64>, Vec<f64>)| passes::zigzag(x, p, passes::resolution(x), &opts.zigzag);
    let (zz_temp, zz_psal) = (zz(&a.temp), zz(&a.psal));
    if zz_temp.marked || zz_psal.marked {
        m |= BY_ZIGZAG;
    }
    if a.all_up {
        m |= IS_UP;
    }
    let c = plats.entry(a.platform_code.clone()).or_default();
    c[0] += 1;
    match mark_strs(m).0 {
        passes::PASS_MIXED => c[3] += 1,
        passes::PASS_UP => c[2] += 1,
        _ => c[1] += 1,
    }
    for (bit, slot) in [(BY_STORED, 4), (BY_REPEAT, 5), (BY_ZIGZAG, 6)] {
        if m & bit != 0 {
            c[slot] += 1;
        }
    }
    if m != 0 && opts.pass_report.is_some() {
        let join = |s: &BTreeSet<String>| s.iter().filter(|v| !v.is_empty()).cloned().collect::<Vec<_>>().join(",");
        rows.push(ProfRow {
            platform_code: a.platform_code.clone(),
            profile_no: a.profile_no,
            ts_ms: a.ts_ms,
            lon: a.lon,
            lat: a.lat,
            mark: m,
            n_obs: a.n_obs,
            pres_min: a.pres_min,
            pres_max: a.pres_max,
            files: join(&a.files),
            src_profile_nos: a.src_profile_nos.iter().map(|n| n.to_string()).collect::<Vec<_>>().join(","),
            directions: join(&a.directions),
            n_temp: a.temp.1.len(),
            n_repeat,
            zz_temp,
            zz_psal,
        });
    }
    marks.insert((a.platform_code, a.profile_no), m);
}

/// Mark the profiles of `src` and write them to `dest` (see the module docs).
pub fn run(src: &Path, dest: &Path, opts: &Opts) -> Result<Stats, Box<dyn Error>> {
    let scan = || {
        LazyFrame::scan_parquet(src, common::seq_scan_args())
            .map_err(|e| format!("Cannot scan {}: {}", src.display(), e))
    };
    let empty = scan()?.slice(0, 0).collect()?;
    let schema = empty.schema();
    for c in ["platform_code", "profile_no", "pres"] {
        if !schema.contains(c) {
            return Err(format!("{} has no `{}` column", src.display(), c).into());
        }
    }
    for c in [passes::COL_CAST_PASS, passes::COL_MIXED_BY] {
        if schema.contains(c) {
            return Err(format!("{} already has the `{}` column: it was marked before", src.display(), c).into());
        }
    }
    // The cast columns of markpres (0.38 on), and the pass column (0.41 on).
    let has_marks = upcast::MARK_COLUMNS.iter().all(|c| schema.contains(c));
    let has_pass = schema.contains(upcast::COL_SRC_PASS);
    if !has_marks {
        if opts.upcast == UpcastAction::Drop {
            return Err(format!(
                "{} has no `{}` column: run markpres on the per-file Parquet before the merge",
                src.display(),
                upcast::COL_IS_UPCAST
            )
            .into());
        }
        eprintln!("markpass: {} was not marked by markpres: no cast is counted, and test 1 is skipped.", src.display());
    } else if !has_pass {
        eprintln!("markpass: {} was marked by markpres before 0.41 (no `src_pass`): test 1 is skipped.", src.display());
    }
    let drop = opts.upcast == UpcastAction::Drop;
    let cast_report = opts.report.as_deref().filter(|_| has_marks);
    let opt = |name: &str, dtype: DataType| {
        if schema.contains(name) { col(name).cast(dtype) } else { lit(NULL).cast(dtype).alias(name) }
    };
    let total =
        scan()?.select([len().alias("n")]).collect()?.column("n")?.cast(&DataType::UInt64)?.u64()?.get(0).unwrap_or(0)
            as usize;
    let step = common::chunk_rows();

    // The columns the passes below read, one window at a time.
    let window = |offset: usize, count: usize| -> Result<DataFrame, Box<dyn Error>> {
        Ok(scan()?
            .slice(offset as i64, count as IdxSize)
            .select([
                opt("filename", DataType::String),
                col("platform_code").cast(DataType::String),
                col("profile_no").cast(DataType::UInt32),
                opt("profile_timestamp", DataType::Int64),
                opt("longitude", DataType::Float64),
                opt("latitude", DataType::Float64),
                col("pres").cast(DataType::Float32),
                opt("temp", DataType::Float32),
                opt("psal", DataType::Float32),
                opt(upcast::COL_DIRECTION, DataType::String),
                opt(upcast::COL_SRC_PROFILE_NO, DataType::UInt32),
                opt(upcast::COL_SRC_OBSERVATION_NO, DataType::UInt32),
                opt(upcast::COL_OUTCOME, DataType::String),
                opt(upcast::COL_IS_UPCAST, DataType::Boolean),
                opt(upcast::COL_SRC_PASS, DataType::String),
            ])
            .collect()?)
    };
    type GroupKey = (String, String, Option<i64>, u64, u64);
    let key_at = |df: &DataFrame, i: usize| -> Result<GroupKey, Box<dyn Error>> {
        Ok((
            df.column("filename")?.str()?.get(i).unwrap_or("").to_string(),
            df.column("platform_code")?.str()?.get(i).unwrap_or("").to_string(),
            df.column("profile_timestamp")?.i64()?.get(i),
            df.column("longitude")?.f64()?.get(i).unwrap_or(f64::NAN).to_bits(),
            df.column("latitude")?.f64()?.get(i).unwrap_or(f64::NAN).to_bits(),
        ))
    };

    // Pass 1: decide each profile; and the profiles that lose rows, and the
    // handled casts (any record with an outcome other than `sorted`).
    let mut touched: HashSet<(String, u32)> = HashSet::new();
    let mut handled: HashSet<GroupKey> = HashSet::new();
    let mut marks: HashMap<(String, u32), u8> = HashMap::new();
    let mut prof_rows: Vec<ProfRow> = Vec::new();
    let mut plats: BTreeMap<String, PlatCounts> = BTreeMap::new();
    let mut cur: Option<ProfAcc> = None;
    let mut offset = 0usize;
    while offset < total {
        let count = step.min(total - offset);
        let df = window(offset, count)?;
        let fname = df.column("filename")?.str()?;
        let pc = df.column("platform_code")?.str()?;
        let pn = df.column("profile_no")?.u32()?;
        let ts = df.column("profile_timestamp")?.i64()?;
        let lon = df.column("longitude")?.f64()?;
        let lat = df.column("latitude")?.f64()?;
        let pres = df.column("pres")?.f32()?;
        let temp = df.column("temp")?.f32()?;
        let psal = df.column("psal")?.f32()?;
        let dir = df.column(upcast::COL_DIRECTION)?.str()?;
        let spn = df.column(upcast::COL_SRC_PROFILE_NO)?.u32()?;
        let oc = df.column(upcast::COL_OUTCOME)?.str()?;
        let up = df.column(upcast::COL_IS_UPCAST)?.bool()?;
        let sp = df.column(upcast::COL_SRC_PASS)?.str()?;
        for i in 0..df.height() {
            let (p, n) = (pc.get(i).unwrap_or(""), pn.get(i).unwrap_or(0));
            let o = oc.get(i).unwrap_or("");
            let outcome = if has_marks {
                Outcome::parse(o)
                    .ok_or_else(|| format!("{}: unknown {} `{}`", src.display(), upcast::COL_OUTCOME, o))?
            } else {
                Outcome::Sorted
            };
            let is_up = up.get(i).unwrap_or(false);
            if cast_report.is_some() && outcome != Outcome::Sorted {
                handled.insert(key_at(&df, i)?);
            }
            if drop && is_up {
                touched.insert((p.to_string(), n));
                continue;
            }
            if cur.as_ref().is_none_or(|a| a.profile_no != n || a.platform_code != p) {
                if let Some(a) = cur.take() {
                    finish(a, opts, &mut marks, &mut prof_rows, &mut plats);
                }
                if marks.contains_key(&(p.to_string(), n)) {
                    return Err(format!(
                        "{}: the rows of profile {}:{} are not contiguous (markpass reads the output of concat \
                         convert, or of a row filter after it)",
                        src.display(),
                        p,
                        n
                    )
                    .into());
                }
                cur = Some(ProfAcc {
                    platform_code: p.to_string(),
                    profile_no: n,
                    ts_ms: ts.get(i),
                    lon: lon.get(i).unwrap_or(f64::NAN),
                    lat: lat.get(i).unwrap_or(f64::NAN),
                    n_obs: 0,
                    pres_min: f32::INFINITY,
                    pres_max: f32::NEG_INFINITY,
                    files: BTreeSet::new(),
                    src_profile_nos: BTreeSet::new(),
                    directions: BTreeSet::new(),
                    all_up: has_pass,
                    stored: false,
                    temp: (Vec::new(), Vec::new()),
                    psal: (Vec::new(), Vec::new()),
                });
            }
            let a = cur.as_mut().expect("a profile is open");
            a.n_obs += 1;
            if a.files.len() < 64 {
                a.files.insert(fname.get(i).unwrap_or("").to_string());
            }
            if let Some(s) = spn.get(i) {
                a.src_profile_nos.insert(s);
            }
            a.directions.insert(dir.get(i).unwrap_or("").to_string());
            if has_pass {
                let v = sp.get(i).unwrap_or("");
                let pass = Pass::parse(v)
                    .ok_or_else(|| format!("{}: unknown {} `{}`", src.display(), upcast::COL_SRC_PASS, v))?;
                a.all_up &= pass == Pass::Up;
                a.stored |= match pass {
                    Pass::Mixed => true,
                    Pass::Whole => !drop || outcome == Outcome::KeptWhole,
                    Pass::Down | Pass::Up => false,
                };
            }
            if let Some(pv) = pres.get(i).filter(|v| v.is_finite()) {
                a.pres_min = a.pres_min.min(pv);
                a.pres_max = a.pres_max.max(pv);
                if let Some(t) = temp.get(i).filter(|v| v.is_finite()) {
                    a.temp.0.push(pv as f64);
                    a.temp.1.push(t as f64);
                }
                if let Some(s) = psal.get(i).filter(|v| v.is_finite()) {
                    a.psal.0.push(pv as f64);
                    a.psal.1.push(s as f64);
                }
            }
        }
        offset += count;
    }
    if let Some(a) = cur.take() {
        finish(a, opts, &mut marks, &mut prof_rows, &mut plats);
    }
    // A profile that lost only some rows is renumbered; one that lost all is gone.
    touched.retain(|k| marks.contains_key(k));

    // Pass 1b (cast report): every row of the handled casts, by record.
    let mut groups: Vec<(GroupMeta, BTreeMap<u32, RecAcc>)> = Vec::new();
    let mut index: HashMap<GroupKey, usize> = HashMap::new();
    let mut offset = if handled.is_empty() { total } else { 0 };
    while offset < total {
        let count = step.min(total - offset);
        let df = window(offset, count)?;
        let pres = df.column("pres")?.f32()?;
        let spn = df.column(upcast::COL_SRC_PROFILE_NO)?.u32()?;
        let sobs = df.column(upcast::COL_SRC_OBSERVATION_NO)?.u32()?;
        let oc = df.column(upcast::COL_OUTCOME)?.str()?;
        let up = df.column(upcast::COL_IS_UPCAST)?.bool()?;
        for i in 0..df.height() {
            let key = key_at(&df, i)?;
            if !handled.contains(&key) {
                continue;
            }
            let outcome = Outcome::parse(oc.get(i).unwrap_or("")).unwrap_or(Outcome::Sorted);
            let g = match index.get(&key) {
                Some(&g) => g,
                None => {
                    let meta = GroupMeta {
                        filename: key.0.clone(),
                        platform_code: key.1.clone(),
                        ts_ms: key.2,
                        lon: f64::from_bits(key.3),
                        lat: f64::from_bits(key.4),
                    };
                    groups.push((meta, BTreeMap::new()));
                    index.insert(key, groups.len() - 1);
                    groups.len() - 1
                }
            };
            groups[g]
                .1
                .entry(spn.get(i).unwrap_or(0))
                .or_insert_with(|| RecAcc { outcome, rows: Vec::new() })
                .rows
                .push((sobs.get(i).unwrap_or(0), pres.get(i), up.get(i).unwrap_or(false)));
        }
        offset += count;
    }

    // Pass 2: copy the rows with the marks (without the dropped upcasts in drop
    // mode, renumbering the profiles that lost rows).
    if let Some(dir) = dest.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(dir).map_err(|e| format!("Cannot create {}: {}", dir.display(), e))?;
    }
    let to_drop: Vec<&str> = upcast::MARK_COLUMNS
        .iter()
        .chain(&[upcast::COL_SRC_DIRECTION, upcast::COL_SRC_PASS])
        .copied()
        .filter(|c| schema.contains(c))
        .collect();
    let with_marks = |df: DataFrame, pass: Vec<&'static str>, by: Vec<&'static str>| -> PolarsResult<DataFrame> {
        let mut df = df.drop_many(to_drop.iter().copied());
        let at = df.get_column_index(upcast::COL_DIRECTION).map_or(df.width(), |i| i + 1);
        df.insert_column(at, Series::new(passes::COL_CAST_PASS.into(), pass))?;
        df.insert_column(at + 1, Series::new(passes::COL_MIXED_BY.into(), by))?;
        Ok(df)
    };
    let out_empty = with_marks(empty.clone(), Vec::new(), Vec::new())?;
    let out = std::fs::File::create(dest).map_err(|e| format!("Cannot create {}: {}", dest.display(), e))?;
    let mut writer = ParquetWriter::new(out).set_parallel(false).batched(&out_empty.schema())?;
    let renumber = schema.contains("observation_no") && !touched.is_empty();
    let mut next: HashMap<(String, u32), u32> = HashMap::new();
    let mut stats = Stats { n_rows: total as u64, ..Stats::default() };
    let mut wrote_any = false;
    let mut last: Option<(String, u32, u8)> = None;
    let mut offset = 0usize;
    while offset < total {
        let count = step.min(total - offset);
        let mut df = scan()?.slice(offset as i64, count as IdxSize).collect()?;
        if drop {
            let up = df.column(upcast::COL_IS_UPCAST)?.bool()?;
            let keep: BooleanChunked = up.into_iter().map(|v| Some(!v.unwrap_or(false))).collect();
            let kept = df.filter(&keep)?;
            stats.n_dropped += (df.height() - kept.height()) as u64;
            df = kept;
        }
        if df.height() == 0 {
            offset += count;
            continue;
        }
        let pc_s = df.column("platform_code")?.cast(&DataType::String)?;
        let pc = pc_s.str()?;
        let pn_s = df.column("profile_no")?.cast(&DataType::UInt32)?;
        let pn = pn_s.u32()?;
        let mut pass = Vec::with_capacity(df.height());
        let mut by = Vec::with_capacity(df.height());
        for i in 0..df.height() {
            let (p, n) = (pc.get(i).unwrap_or(""), pn.get(i).unwrap_or(0));
            let m = match &last {
                Some((lp, ln, m)) if *ln == n && lp == p => *m,
                _ => {
                    let m = *marks.get(&(p.to_string(), n)).ok_or_else(|| {
                        format!("{}: profile {}:{} changed between passes", src.display(), p, n)
                    })?;
                    last = Some((p.to_string(), n, m));
                    m
                }
            };
            let (a, b) = mark_strs(m);
            pass.push(a);
            by.push(b);
        }
        if renumber {
            let old_s = df.column("observation_no")?.clone();
            let old = old_s.cast(&DataType::UInt32)?;
            let old = old.u32()?;
            let new: UInt32Chunked = (0..df.height())
                .map(|i| {
                    let key = (pc.get(i).unwrap_or("").to_string(), pn.get(i).unwrap_or(0));
                    if touched.contains(&key) {
                        let n = next.entry(key).or_insert(0);
                        *n += 1;
                        Some(*n)
                    } else {
                        old.get(i)
                    }
                })
                .collect();
            let new = new.into_series().with_name("observation_no".into()).cast(old_s.dtype())?;
            df.with_column(new)?;
        }
        let mut df = with_marks(df, pass, by)?;
        // A filtered or replaced column can be chunked unlike the others, which
        // the batched writer refuses.
        df.align_chunks();
        writer.write_batch(&df)?;
        wrote_any = true;
        offset += count;
    }
    if !wrote_any {
        writer.write_batch(&out_empty)?;
    }
    writer.finish()?;

    for c in plats.values() {
        stats.n_profiles += c[0];
        stats.n_down += c[1];
        stats.n_up += c[2];
        stats.n_mixed += c[3];
        stats.n_stored += c[4];
        stats.n_repeat += c[5];
        stats.n_zigzag += c[6];
    }
    if let Some(prefix) = cast_report {
        let mut found = casts_of(groups);
        stats.n_casts = found.casts.len() as u64;
        upcast::write_reports(prefix, None, &mut found, false)?;
    }
    if let Some(prefix) = &opts.pass_report {
        write_pass_reports(prefix, opts, &stats, &plats, &mut prof_rows)?;
    }
    if drop {
        eprintln!("markpass: {} of {} level(s) dropped (upcasts).", stats.n_dropped, stats.n_rows);
    }
    eprintln!(
        "markpass: {} profile(s): {} down, {} up, {} mixed (stored {}, repeat {}, zigzag {}).",
        stats.n_profiles, stats.n_down, stats.n_up, stats.n_mixed, stats.n_stored, stats.n_repeat, stats.n_zigzag
    );
    Ok(stats)
}

/// Write `<prefix>.summary.tsv`, `.platforms.tsv` and `.profiles.tsv` (the `up`
/// and `mixed` profiles, by platform and profile).
fn write_pass_reports(
    prefix: &Path,
    opts: &Opts,
    st: &Stats,
    plats: &BTreeMap<String, PlatCounts>,
    rows: &mut [ProfRow],
) -> Result<(), Box<dyn Error>> {
    if let Some(parent) = prefix.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("Cannot create report directory {}: {}", parent.display(), e))?;
    }
    let (r, z) = (&opts.repeat, &opts.zigzag);
    let mut f = upcast::create(&upcast::with_suffix(prefix, ".summary.tsv"))?;
    writeln!(
        f,
        "upcast\trepeat_min_share\trepeat_min_levels\trepeat_min_diff\trepeat_up\tzigzag_min_offset\t\
         zigzag_min_run\tzigzag_max_smoothness\tn_profiles\tn_down\tn_up\tn_mixed\tn_stored\tn_repeat\tn_zigzag\t\
         n_platforms"
    )?;
    writeln!(
        f,
        "{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}",
        opts.upcast.as_str(),
        r.min_share,
        r.min_levels,
        r.min_diff,
        r.up,
        z.min_offset,
        z.min_run,
        z.max_smoothness,
        st.n_profiles,
        st.n_down,
        st.n_up,
        st.n_mixed,
        st.n_stored,
        st.n_repeat,
        st.n_zigzag,
        plats.len(),
    )?;
    f.flush()?;

    let mut f = upcast::create(&upcast::with_suffix(prefix, ".platforms.tsv"))?;
    writeln!(f, "platform_code\tn_profiles\tn_down\tn_up\tn_mixed\tn_stored\tn_repeat\tn_zigzag")?;
    for (code, c) in plats {
        writeln!(f, "{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}", code, c[0], c[1], c[2], c[3], c[4], c[5], c[6])?;
    }
    f.flush()?;

    rows.sort_by(|a, b| (&a.platform_code, a.profile_no).cmp(&(&b.platform_code, b.profile_no)));
    let mut f = upcast::create(&upcast::with_suffix(prefix, ".profiles.tsv"))?;
    writeln!(
        f,
        "platform_code\tprofile_no\tprofile_timestamp\tlongitude\tlatitude\tcast_pass\tmixed_by\tn_obs\tpres_min\t\
         pres_max\tfilename\tsrc_profile_no\tdirection\tn_temp\tn_repeat\tzigzag_temp_run\tzigzag_temp_smoothness\t\
         zigzag_psal_run\tzigzag_psal_smoothness"
    )?;
    let fp = |v: f32| if v.is_finite() { v.to_string() } else { String::new() };
    for p in rows.iter() {
        let (pass, by) = mark_strs(p.mark);
        writeln!(
            f,
            "{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}",
            p.platform_code,
            p.profile_no,
            upcast::fmt_ts(p.ts_ms),
            p.lon,
            p.lat,
            pass,
            by,
            p.n_obs,
            fp(p.pres_min),
            fp(p.pres_max),
            p.files,
            p.src_profile_nos,
            p.directions,
            p.n_temp,
            p.n_repeat,
            p.zz_temp.run_len,
            upcast::fmt_f(p.zz_temp.smoothness),
            p.zz_psal.run_len,
            upcast::fmt_f(p.zz_psal.smoothness),
        )?;
    }
    f.flush()?;
    Ok(())
}

/// The casts of the handled groups, counted as `markpres` counts them.
fn casts_of(groups: Vec<(GroupMeta, BTreeMap<u32, RecAcc>)>) -> Found {
    // The settings only set each record's shape, which the report does not use.
    let cfg = UpcastConfig::default();
    let mut found = Found::default();
    for (meta, recs) in groups {
        let mut infos = Vec::with_capacity(recs.len());
        let mut outcomes = Vec::with_capacity(recs.len());
        for (profile_no, mut r) in recs {
            r.rows.sort_by_key(|x| x.0);
            let vals: Vec<f32> = r.rows.iter().filter_map(|x| x.1.filter(|v| v.is_finite())).collect();
            infos.push(RecInfo {
                profile_no,
                n_obs: r.rows.len(),
                n_rows_after: r.rows.iter().filter(|x| x.2).count(),
                m: upcast::measure(&vals, &cfg),
                // The outcomes are already decided: validity is not needed.
                valid: Default::default(),
                // The measures are not written here, so the mark is not needed.
                direction: String::new(),
            });
            outcomes.push(r.outcome);
        }
        let has = |o: Outcome| outcomes.contains(&o);
        let case = if has(Outcome::KeptWhole) {
            Some(CastCase::KeptWhole)
        } else if has(Outcome::Dropped) {
            Some(CastCase::SplitRecords)
        } else if has(Outcome::MarkUp) {
            Some(CastCase::SplitByMark)
        } else if has(Outcome::Trimmed) {
            Some(CastCase::OneRecord)
        } else if has(Outcome::KeptUpOnly) {
            Some(CastCase::UpOnly)
        } else {
            None
        };
        // Only the cast rows are written, so skip the measures.
        let mut one = Found::default();
        upcast::report_group(&meta, &infos, &outcomes, case, &mut one);
        found.casts.extend(one.casts);
    }
    found
}
