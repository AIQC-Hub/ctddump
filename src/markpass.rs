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
use crate::passes::{self, BranchConfig, DenseConfig, RepeatConfig, ZigzagConfig};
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

/// The platform codes test 5 skips by default.
pub const DEFAULT_DENSE_SKIP: [&str; 1] = ["SHIP"];

/// Options for [`run`].
#[derive(Debug, Clone)]
pub struct Opts {
    pub upcast: UpcastAction,
    pub repeat: RepeatConfig,
    pub zigzag: ZigzagConfig,
    pub branches: BranchConfig,
    pub dense: DenseConfig,
    /// Platform codes test 5 skips: catch-all codes (`SHIP`) whose profiles
    /// come from many platforms, so a median density means little.
    pub dense_skip: Vec<String>,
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
            branches: BranchConfig::default(),
            dense: DenseConfig::default(),
            dense_skip: DEFAULT_DENSE_SKIP.iter().map(|s| s.to_string()).collect(),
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
    pub n_branches: u64,
    pub n_dense: u64,
    /// Profiles by severity and reason, in the order of [`passes::ISSUE_COUNTS`].
    pub issues: [u64; 10],
}

/// The columns of `markpres` that `markpass` keeps: the record's source numbers,
/// so the stored order can be rebuilt downstream (sort by `filename`,
/// `src_profile_no`, `src_observation_no`). The profiles a split cast becomes
/// both keep the record's own numbers.
pub const KEPT_COLUMNS: [&str; 2] = [upcast::COL_SRC_PROFILE_NO, upcast::COL_SRC_OBSERVATION_NO];

/// Bits of a profile's mark: which tests found it.
const BY_STORED: u8 = 1;
const BY_REPEAT: u8 = 2;
const BY_ZIGZAG: u8 = 4;
const BY_BRANCHES: u8 = 8;
const BY_DENSE: u8 = 16;
/// The test bits, in the order [`passes::COL_MIXED_BY`] names them.
const TESTS: [(u8, &str); 5] =
    [(BY_STORED, "stored"), (BY_REPEAT, "repeat"), (BY_ZIGZAG, "zigzag"), (BY_BRANCHES, "branches"), (BY_DENSE, "dense")];
const ALL_TESTS: u8 = 31;
/// Set when every row of the profile is an upcast row.
const IS_UP: u8 = 32;

/// [`passes::COL_MIXED_BY`] for each combination of the test bits: the names
/// joined by `+`.
fn mixed_by_table() -> Vec<String> {
    (0..=ALL_TESTS)
        .map(|m| TESTS.iter().filter(|(b, _)| m & b != 0).map(|(_, n)| *n).collect::<Vec<_>>().join("+"))
        .collect()
}

/// `cast_pass` and `mixed_by` of a mark, `table` from [`mixed_by_table`].
fn mark_strs(m: u8, table: &[String]) -> (&'static str, &str) {
    let tests = m & ALL_TESTS;
    if tests != 0 {
        (passes::PASS_MIXED, table[tests as usize].as_str())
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
    /// The direction marks of the rows ([`passes::dir_bit`], or-ed).
    dirs: u8,
    all_up: bool,
    stored: bool,
    /// Pressure and value of the levels with both finite, in row order.
    temp: (Vec<f64>, Vec<f64>),
    psal: (Vec<f64>, Vec<f64>),
    /// Every finite pressure, in row order (test 5).
    pres: Vec<f64>,
    /// Where the finite pressures came from: [`SRC_PRES`] and [`SRC_DEPH`]
    /// bits, from `pres_conv`.
    pres_src: u8,
}

/// A level whose pressure was stored as `PRES` (`pres_conv` 0).
const SRC_PRES: u8 = 1;
/// A level whose pressure was converted from `DEPH` (`pres_conv` 1).
const SRC_DEPH: u8 = 2;

/// The per-profile facts `markpass` writes on every row (0.43 on), for
/// nrtqc-diff's own marks. NaN is written as null.
#[derive(Debug, Clone, Copy)]
struct Facts {
    temp_resolution: f32,
    psal_resolution: f32,
    n_pres: u32,
    density: f32,
    density_ratio: f32,
    irregularity: f32,
    pres_src: u8,
    /// `branches` measures for temperature, then salinity: separation, ratio,
    /// switch share.
    branches: [f32; 6],
}

/// The fact columns, in the order they follow `pass_reason`.
pub const FACT_COLUMNS: [&str; 13] = [
    "temp_resolution",
    "psal_resolution",
    "n_pres",
    "pres_density",
    "pres_density_ratio",
    "pres_irregularity",
    "pres_source",
    "branches_temp_sep",
    "branches_temp_ratio",
    "branches_temp_switch",
    "branches_psal_sep",
    "branches_psal_ratio",
    "branches_psal_switch",
];

/// The `pres_source` text for [`SRC_PRES`]/[`SRC_DEPH`] bits.
fn pres_source(bits: u8) -> &'static str {
    match bits {
        SRC_PRES => "PRES",
        SRC_DEPH => "DEPH",
        3 => "PRES+DEPH",
        _ => "",
    }
}

/// What pass 2 writes for one profile: the mark, the reasons, the facts.
type Marked = (u8, u8, Facts);

/// An `up` or `mixed` profile, for the profiles TSV.
struct ProfRow {
    platform_code: String,
    profile_no: u32,
    ts_ms: Option<i64>,
    lon: f64,
    lat: f64,
    mark: u8,
    /// The reasons ([`passes::pass_issue`]).
    reasons: u8,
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
    br_temp: passes::Branches,
    br_psal: passes::Branches,
    spacing: passes::Spacing,
    /// The density over the platform's median (NaN without one).
    density_ratio: f64,
}

/// A profile decided by tests 1 to 4, waiting for test 5, which needs its
/// platform's median density (so after the whole file is read).
struct Pending {
    /// Index into the platform names.
    plat: u32,
    profile_no: u32,
    mark: u8,
    dirs: u8,
    /// Counts in the platform's median density.
    base: bool,
    /// Not up: test 5 runs on it.
    tested: bool,
    spacing: passes::Spacing,
    /// The facts but the density ratio, which needs the platform's median.
    facts: Facts,
    /// The report row, kept for profiles marked or candidates (with a pass
    /// report).
    row: Option<Box<ProfRow>>,
}

/// Per-platform counts: profiles, down, up, mixed, stored, repeat, zigzag,
/// branches, dense, then [`passes::ISSUE_COUNTS`].
type PlatCounts = [u64; 19];
/// Where [`passes::ISSUE_COUNTS`] start in [`PlatCounts`].
const ISSUE_AT: usize = 9;

/// Run tests 1 to 4 on one profile and keep what test 5 needs.
fn finish(a: ProfAcc, opts: &Opts, plat_ix: &mut HashMap<String, u32>, plat_names: &mut Vec<String>, pending: &mut Vec<Pending>) {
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
    // Tests 4 and 5 leave up profiles alone: one upcast is one stored pass
    // that test 1 has seen, and gliders sample their climbs densely.
    let spacing = passes::spacing(&a.pres);
    let br = |(p, x): &(Vec<f64>, Vec<f64>)| {
        if a.all_up {
            passes::Branches::default()
        } else {
            passes::branches(x, p, passes::resolution(x), spacing.irregularity, &opts.branches)
        }
    };
    let (br_temp, br_psal) = (br(&a.temp), br(&a.psal));
    if br_temp.marked || br_psal.marked {
        m |= BY_BRANCHES;
    }
    if a.all_up {
        m |= IS_UP;
    }
    let base = m == 0 && passes::dense_base(&spacing);
    // Only these can be marked by test 5, so only they need a report row now.
    let candidate = !a.all_up
        && spacing.n_distinct >= opts.dense.min_levels
        && spacing.irregularity >= opts.dense.min_irregularity;
    let plat = match plat_ix.get(&a.platform_code) {
        Some(&i) => i,
        None => {
            plat_names.push(a.platform_code.clone());
            plat_ix.insert(a.platform_code.clone(), (plat_names.len() - 1) as u32);
            (plat_names.len() - 1) as u32
        }
    };
    // A down profile with a misleading mark is warned whatever test 5 says.
    let warned = passes::pass_issue(false, a.all_up, a.dirs) != 0;
    let res = |x: &[f64]| if x.len() < 2 { f32::NAN } else { passes::resolution(x) as f32 };
    let facts = Facts {
        temp_resolution: res(&a.temp.1),
        psal_resolution: res(&a.psal.1),
        n_pres: spacing.n_distinct as u32,
        density: spacing.density as f32,
        density_ratio: f32::NAN,
        irregularity: spacing.irregularity as f32,
        pres_src: a.pres_src,
        branches: [
            br_temp.sep as f32,
            br_temp.ratio as f32,
            br_temp.switch as f32,
            br_psal.sep as f32,
            br_psal.ratio as f32,
            br_psal.switch as f32,
        ],
    };
    let row = ((m & (ALL_TESTS | IS_UP)) != 0 || candidate || warned).then(|| {
        let join = |s: &BTreeSet<String>| s.iter().filter(|v| !v.is_empty()).cloned().collect::<Vec<_>>().join(",");
        Box::new(ProfRow {
            platform_code: a.platform_code.clone(),
            profile_no: a.profile_no,
            ts_ms: a.ts_ms,
            lon: a.lon,
            lat: a.lat,
            mark: m,
            reasons: 0,
            n_obs: a.n_obs,
            pres_min: a.pres_min,
            pres_max: a.pres_max,
            files: join(&a.files),
            src_profile_nos: a.src_profile_nos.iter().map(|n| n.to_string()).collect::<Vec<_>>().join(","),
            directions: passes::DIR_LABELS
                .iter()
                .filter(|(b, _)| a.dirs & b != 0)
                .map(|(_, l)| *l)
                .collect::<Vec<_>>()
                .join(","),
            n_temp: a.temp.1.len(),
            n_repeat,
            zz_temp,
            zz_psal,
            br_temp,
            br_psal,
            spacing,
            density_ratio: f64::NAN,
        })
    });
    pending.push(Pending {
        plat,
        profile_no: a.profile_no,
        mark: m,
        dirs: a.dirs,
        base,
        tested: !a.all_up,
        spacing,
        facts,
        row: if opts.pass_report.is_some() { row } else { None },
    });
}

/// Test 5 over the whole file, then the marks, the per-platform counts and the
/// report rows. Returns each platform's median density and the number of
/// profiles in it.
#[allow(clippy::type_complexity)]
fn decide(
    pending: Vec<Pending>,
    plat_names: &[String],
    opts: &Opts,
    marks: &mut HashMap<(String, u32), Marked>,
    rows: &mut Vec<ProfRow>,
    plats: &mut BTreeMap<String, PlatCounts>,
) -> Vec<(f64, usize)> {
    let mut base: Vec<Vec<f64>> = vec![Vec::new(); plat_names.len()];
    for p in pending.iter().filter(|p| p.base) {
        base[p.plat as usize].push(p.spacing.density);
    }
    let medians: Vec<(f64, usize)> = base.into_iter().map(|v| (v.len(), passes::median_of(v))).map(|(n, m)| (m, n)).collect();
    for mut p in pending {
        let name = &plat_names[p.plat as usize];
        let (med, n_base) = medians[p.plat as usize];
        let skip = opts.dense_skip.iter().any(|c| c == name);
        let platform_median = (!skip && n_base >= opts.dense.min_profiles.max(1)).then_some(med);
        let (ratio, dense) = passes::dense(&p.spacing, platform_median, &opts.dense);
        if p.tested && dense {
            p.mark |= BY_DENSE;
        }
        let c = plats.entry(name.clone()).or_default();
        c[0] += 1;
        if p.mark & ALL_TESTS != 0 {
            c[3] += 1;
        } else if p.mark & IS_UP != 0 {
            c[2] += 1;
        } else {
            c[1] += 1;
        }
        for (slot, (bit, _)) in TESTS.iter().enumerate() {
            if p.mark & bit != 0 {
                c[4 + slot] += 1;
            }
        }
        let mixed = p.mark & ALL_TESTS != 0;
        let reasons = passes::pass_issue(mixed, p.mark & IS_UP != 0, p.dirs);
        for slot in passes::issue_slots(mixed, reasons) {
            c[ISSUE_AT + slot] += 1;
        }
        if let Some(mut r) = p.row.take() {
            if p.mark != 0 || reasons != 0 {
                r.mark = p.mark;
                r.reasons = reasons;
                r.density_ratio = ratio;
                rows.push(*r);
            }
        }
        p.facts.density_ratio = ratio as f32;
        marks.insert((name.clone(), p.profile_no), (p.mark, reasons, p.facts));
    }
    medians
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
                opt("pres_conv", DataType::Int8),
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
    let mut marks: HashMap<(String, u32), Marked> = HashMap::new();
    let mut prof_rows: Vec<ProfRow> = Vec::new();
    let mut plats: BTreeMap<String, PlatCounts> = BTreeMap::new();
    let mut plat_ix: HashMap<String, u32> = HashMap::new();
    let mut plat_names: Vec<String> = Vec::new();
    let mut pending: Vec<Pending> = Vec::new();
    let mut seen: HashSet<(u32, u32)> = HashSet::new();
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
        let conv = df.column("pres_conv")?.i8()?;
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
                    finish(a, opts, &mut plat_ix, &mut plat_names, &mut pending);
                    let last = pending.last().expect("a profile was just finished");
                    seen.insert((last.plat, last.profile_no));
                }
                if plat_ix.get(p).is_some_and(|&ix| seen.contains(&(ix, n))) {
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
                    dirs: 0,
                    all_up: has_pass,
                    stored: false,
                    temp: (Vec::new(), Vec::new()),
                    psal: (Vec::new(), Vec::new()),
                    pres: Vec::new(),
                    pres_src: 0,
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
            a.dirs |= passes::dir_bit(dir.get(i));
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
                a.pres.push(pv as f64);
                a.pres_src |= match conv.get(i) {
                    Some(1) => SRC_DEPH,
                    Some(_) => SRC_PRES,
                    None => 0,
                };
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
        finish(a, opts, &mut plat_ix, &mut plat_names, &mut pending);
    }
    std::mem::drop(seen);
    let medians = decide(pending, &plat_names, opts, &mut marks, &mut prof_rows, &mut plats);
    let plat_medians: BTreeMap<String, (f64, usize)> = plat_names.into_iter().zip(medians).collect();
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
    // `src_profile_no` and `src_observation_no` stay (0.42 on): with them the
    // stored order of every record can be rebuilt from the cleaned data.
    let to_drop: Vec<&str> = upcast::MARK_COLUMNS
        .iter()
        .chain(&[upcast::COL_SRC_DIRECTION, upcast::COL_SRC_PASS, upcast::COL_SRC_PART])
        .copied()
        .filter(|c| !KEPT_COLUMNS.contains(c) && schema.contains(c))
        .collect();
    for c in FACT_COLUMNS {
        if schema.contains(c) {
            return Err(format!("{} already has the `{}` column: it was marked before", src.display(), c).into());
        }
    }
    let has_conv = schema.contains("pres_conv");
    let with_marks = |df: DataFrame,
                      pass: Vec<&str>,
                      by: Vec<&str>,
                      sev: Vec<&str>,
                      why: Vec<&str>,
                      facts: Vec<Facts>|
     -> PolarsResult<DataFrame> {
        let mut df = df.drop_many(to_drop.iter().copied());
        let at = df.get_column_index(upcast::COL_DIRECTION).map_or(df.width(), |i| i + 1);
        df.insert_column(at, Series::new(passes::COL_CAST_PASS.into(), pass))?;
        df.insert_column(at + 1, Series::new(passes::COL_MIXED_BY.into(), by))?;
        df.insert_column(at + 2, Series::new(passes::COL_PASS_SEVERITY.into(), sev))?;
        df.insert_column(at + 3, Series::new(passes::COL_PASS_REASON.into(), why))?;
        let f32s = |get: &dyn Fn(&Facts) -> f32| -> Vec<Option<f32>> {
            facts.iter().map(|f| Some(get(f)).filter(|v| v.is_finite())).collect()
        };
        let src: Vec<Option<&str>> = facts.iter().map(|f| has_conv.then(|| pres_source(f.pres_src))).collect();
        let cols = [
            Series::new(FACT_COLUMNS[0].into(), f32s(&|f| f.temp_resolution)),
            Series::new(FACT_COLUMNS[1].into(), f32s(&|f| f.psal_resolution)),
            Series::new(FACT_COLUMNS[2].into(), facts.iter().map(|f| f.n_pres).collect::<Vec<u32>>()),
            Series::new(FACT_COLUMNS[3].into(), f32s(&|f| f.density)),
            Series::new(FACT_COLUMNS[4].into(), f32s(&|f| f.density_ratio)),
            Series::new(FACT_COLUMNS[5].into(), f32s(&|f| f.irregularity)),
            Series::new(FACT_COLUMNS[6].into(), src),
            Series::new(FACT_COLUMNS[7].into(), f32s(&|f| f.branches[0])),
            Series::new(FACT_COLUMNS[8].into(), f32s(&|f| f.branches[1])),
            Series::new(FACT_COLUMNS[9].into(), f32s(&|f| f.branches[2])),
            Series::new(FACT_COLUMNS[10].into(), f32s(&|f| f.branches[3])),
            Series::new(FACT_COLUMNS[11].into(), f32s(&|f| f.branches[4])),
            Series::new(FACT_COLUMNS[12].into(), f32s(&|f| f.branches[5])),
        ];
        for (k, c) in cols.into_iter().enumerate() {
            df.insert_column(at + 4 + k, c)?;
        }
        Ok(df)
    };
    let out_empty = with_marks(empty.clone(), Vec::new(), Vec::new(), Vec::new(), Vec::new(), Vec::new())?;
    let out = std::fs::File::create(dest).map_err(|e| format!("Cannot create {}: {}", dest.display(), e))?;
    let mut writer = ParquetWriter::new(out).set_parallel(false).batched(&out_empty.schema())?;
    let renumber = schema.contains("observation_no") && !touched.is_empty();
    let mut next: HashMap<(String, u32), u32> = HashMap::new();
    let mut stats = Stats { n_rows: total as u64, ..Stats::default() };
    let mut wrote_any = false;
    let mut last: Option<(String, u32, Marked)> = None;
    let table = mixed_by_table();
    let reason_table = passes::reason_table();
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
        let mut sev = Vec::with_capacity(df.height());
        let mut why = Vec::with_capacity(df.height());
        let mut facts = Vec::with_capacity(df.height());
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
            let (a, b) = mark_strs(m.0, &table);
            pass.push(a);
            by.push(b);
            sev.push(passes::severity(m.0 & ALL_TESTS != 0, m.1));
            why.push(reason_table[m.1 as usize].as_str());
            facts.push(m.2);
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
        let mut df = with_marks(df, pass, by, sev, why, facts)?;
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
    let step = crate::meta::Step::new(if drop { "droppres" } else { "markpass" })
        .with("upcast", if drop { "drop" } else { "keep" })
        .with("repeat", opts.repeat)
        .with("zigzag", opts.zigzag)
        .with("branches", opts.branches)
        .with("dense", opts.dense)
        .with("dense_skip", &opts.dense_skip);
    crate::meta::stamp(dest, &step, &[src])?;

    for c in plats.values() {
        stats.n_profiles += c[0];
        stats.n_down += c[1];
        stats.n_up += c[2];
        stats.n_mixed += c[3];
        stats.n_stored += c[4];
        stats.n_repeat += c[5];
        stats.n_zigzag += c[6];
        stats.n_branches += c[7];
        stats.n_dense += c[8];
        for (k, v) in stats.issues.iter_mut().enumerate() {
            *v += c[ISSUE_AT + k];
        }
    }
    if let Some(prefix) = cast_report {
        let mut found = casts_of(groups);
        stats.n_casts = found.casts.len() as u64;
        upcast::write_reports(prefix, None, &mut found, false)?;
    }
    if let Some(prefix) = &opts.pass_report {
        write_pass_reports(prefix, opts, &stats, &plats, &plat_medians, &mut prof_rows)?;
    }
    if drop {
        eprintln!("markpass: {} of {} level(s) dropped (upcasts).", stats.n_dropped, stats.n_rows);
    }
    eprintln!(
        "markpass: {} profile(s): {} down, {} up, {} mixed (stored {}, repeat {}, zigzag {}, branches {}, dense {}).",
        stats.n_profiles,
        stats.n_down,
        stats.n_up,
        stats.n_mixed,
        stats.n_stored,
        stats.n_repeat,
        stats.n_zigzag,
        stats.n_branches,
        stats.n_dense
    );
    eprintln!(
        "markpass: passes not described by the direction marks: {} error(s), {} warning(s).",
        stats.issues[0], stats.issues[1]
    );
    Ok(stats)
}

/// Write `<prefix>.summary.tsv`, `.platforms.tsv` and `.profiles.tsv` (the `up`
/// and `mixed` profiles and the warned ones, by platform and profile).
fn write_pass_reports(
    prefix: &Path,
    opts: &Opts,
    st: &Stats,
    plats: &BTreeMap<String, PlatCounts>,
    medians: &BTreeMap<String, (f64, usize)>,
    rows: &mut [ProfRow],
) -> Result<(), Box<dyn Error>> {
    if let Some(parent) = prefix.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("Cannot create report directory {}: {}", parent.display(), e))?;
    }
    let (r, z, b, d) = (&opts.repeat, &opts.zigzag, &opts.branches, &opts.dense);
    let mut f = upcast::create(&upcast::with_suffix(prefix, ".summary.tsv"))?;
    writeln!(
        f,
        "upcast\trepeat_min_share\trepeat_min_levels\trepeat_min_diff\trepeat_up\tzigzag_min_offset\t\
         zigzag_min_run\tzigzag_max_smoothness\tbranches_trend_levels\tbranches_window\tbranches_step\t\
         branches_min_levels\tbranches_min_sep\tbranches_max_ratio\tbranches_min_switch\tdense_min_ratio\t\
         dense_min_irregularity\tdense_min_levels\tdense_min_profiles\tn_profiles\tn_down\tn_up\tn_mixed\tn_stored\t\
         n_repeat\tn_zigzag\tn_branches\tn_dense\tn_platforms\t{}\t{}",
        passes::ISSUE_COUNTS.join("\t"),
        passes::ISSUE_COUNTS.iter().map(|n| n.replacen("n_", "platforms_", 1)).collect::<Vec<_>>().join("\t"),
    )?;
    let issue_platforms: Vec<String> = (0..passes::ISSUE_COUNTS.len())
        .map(|k| plats.values().filter(|c| c[ISSUE_AT + k] > 0).count().to_string())
        .collect();
    writeln!(
        f,
        "{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}",
        opts.upcast.as_str(),
        r.min_share,
        r.min_levels,
        r.min_diff,
        r.up,
        z.min_offset,
        z.min_run,
        z.max_smoothness,
        b.trend_levels,
        b.window,
        b.step,
        b.min_levels,
        b.min_sep,
        b.max_ratio,
        b.min_switch,
        d.min_ratio,
        d.min_irregularity,
        d.min_levels,
        d.min_profiles,
        st.n_profiles,
        st.n_down,
        st.n_up,
        st.n_mixed,
        st.n_stored,
        st.n_repeat,
        st.n_zigzag,
        st.n_branches,
        st.n_dense,
        plats.len(),
        st.issues.iter().map(|v| v.to_string()).collect::<Vec<_>>().join("\t"),
        issue_platforms.join("\t"),
    )?;
    f.flush()?;

    let mut f = upcast::create(&upcast::with_suffix(prefix, ".platforms.tsv"))?;
    writeln!(
        f,
        "platform_code\tn_profiles\tn_down\tn_up\tn_mixed\tn_stored\tn_repeat\tn_zigzag\tn_branches\tn_dense\t\
         n_density_base\tdensity_median\t{}",
        passes::ISSUE_COUNTS.join("\t")
    )?;
    for (code, c) in plats {
        let (med, n_base) = medians.get(code).copied().unwrap_or((f64::NAN, 0));
        // The median is used (and written) only from `dense_min_profiles` on.
        let med = if n_base >= d.min_profiles.max(1) { upcast::fmt_f(med) } else { String::new() };
        let counts: Vec<String> = c[..ISSUE_AT].iter().map(|v| v.to_string()).collect();
        let issues: Vec<String> = c[ISSUE_AT..].iter().map(|v| v.to_string()).collect();
        writeln!(f, "{}\t{}\t{}\t{}\t{}", code, counts.join("\t"), n_base, med, issues.join("\t"))?;
    }
    f.flush()?;

    rows.sort_by(|a, b| (&a.platform_code, a.profile_no).cmp(&(&b.platform_code, b.profile_no)));
    let table = mixed_by_table();
    let reason_table = passes::reason_table();
    let mut f = upcast::create(&upcast::with_suffix(prefix, ".profiles.tsv"))?;
    writeln!(
        f,
        "platform_code\tprofile_no\tprofile_timestamp\tlongitude\tlatitude\tcast_pass\tmixed_by\tpass_severity\t\
         pass_reason\tn_obs\tpres_min\t\
         pres_max\tfilename\tsrc_profile_no\tdirection\tn_temp\tn_repeat\tzigzag_temp_run\tzigzag_temp_smoothness\t\
         zigzag_psal_run\tzigzag_psal_smoothness\tbranches_temp_sep\tbranches_temp_ratio\tbranches_temp_switch\t\
         branches_psal_sep\tbranches_psal_ratio\tbranches_psal_switch\tn_pres\tdensity\tdensity_ratio\t\
         gap_irregularity"
    )?;
    let fp = |v: f32| if v.is_finite() { v.to_string() } else { String::new() };
    for p in rows.iter() {
        let (pass, by) = mark_strs(p.mark, &table);
        writeln!(
            f,
            "{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}",
            p.platform_code,
            p.profile_no,
            upcast::fmt_ts(p.ts_ms),
            p.lon,
            p.lat,
            pass,
            by,
            passes::severity(p.mark & ALL_TESTS != 0, p.reasons),
            reason_table[p.reasons as usize],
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
            upcast::fmt_f(p.br_temp.sep),
            upcast::fmt_f(p.br_temp.ratio),
            upcast::fmt_f(p.br_temp.switch),
            upcast::fmt_f(p.br_psal.sep),
            upcast::fmt_f(p.br_psal.ratio),
            upcast::fmt_f(p.br_psal.switch),
            p.spacing.n_distinct,
            upcast::fmt_f(p.spacing.density),
            upcast::fmt_f(p.density_ratio),
            upcast::fmt_f(p.spacing.irregularity),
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
