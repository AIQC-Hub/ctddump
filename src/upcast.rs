//! Find the full down-and-up CTD casts and mark their upcasts (`markpres`).
//!
//! `concat convert` joins the records of one platform, time and position into one
//! profile and sorts it by pressure. For a full cast, a downcast to depth and an
//! upcast back to the surface, that sort interleaves the two passes. The casts can
//! only be found in the stored order, so `markpres` finds them in the per-file
//! Parquet and marks every row ([`mark`], [`MARK_COLUMNS`]); the merge carries the
//! marks through its sort, and `droppres` drops the marked rows later, after the
//! region and QC filters, so its counts describe the data that is kept.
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
//! Every record the step looks at (every record of a group in which some record
//! has levels after its deepest; no other group can be handled, at any setting)
//! gets a [`MeasureRow`] with the measures above, its class and its outcome, so
//! the thresholds can be checked against the distributions
//! (`<prefix>.measures.tsv`). The measures do not depend on the settings, so
//! [`recount`] decides the same records again at other settings from that TSV
//! alone, without merging again.

use std::collections::{BTreeMap, HashMap};
use std::error::Error;
use std::ffi::OsString;
use std::io::Write;
use std::path::{Path, PathBuf};

use chrono::DateTime;
use polars::prelude::*;

/// What `markpres` does with the upcast of a full cast.
#[derive(Copy, Clone, Debug, PartialEq, Eq, clap::ValueEnum)]
pub enum UpcastMode {
    /// Mark the upcast to be dropped, keeping the downcast (default).
    Drop,
    /// Mark nothing: both passes are kept and sorted together (ctddump <= 0.37.2).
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
    /// Split a group by the records' direction marks when the pressures do not:
    /// its `A` records become the upcast, its `D` records the downcast.
    pub direction_split: bool,
    /// Keep the records of a group apart when their pressure ranges overlap
    /// (see [`assign_parts`]): `concat` then makes each part a profile of its
    /// own. Off, every record of a group is joined (ctddump <= 0.42).
    pub split_records: bool,
}

impl Default for UpcastConfig {
    fn default() -> Self {
        UpcastConfig {
            mode: UpcastMode::Drop,
            min_levels: DEFAULT_MIN_LEVELS,
            min_rise: DEFAULT_MIN_RISE,
            min_dbar: DEFAULT_MIN_DBAR,
            direction_split: true,
            split_records: true,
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
    /// The shallowest level before `k`, and after it (`None` when there is none).
    pub min_before: Option<f32>,
    pub min_after: Option<f32>,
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

/// Build the measures from the values the measures TSV keeps (no shape yet).
/// The descent and rise are computed from the shallowest levels exactly as
/// [`measure`] computes them, so a record read back from the TSV classifies the
/// same way as from its pressures.
#[allow(clippy::too_many_arguments)]
pub fn measures_from(
    n: usize,
    k: usize,
    first: f32,
    last: f32,
    min: f32,
    max: f32,
    min_before: Option<f32>,
    min_after: Option<f32>,
) -> Measures {
    Measures {
        n,
        k,
        n_after: n.saturating_sub(k + 1),
        first,
        last,
        min,
        max,
        descent: min_before.map_or(0.0, |b| max as f64 - b as f64),
        rise: min_after.map_or(0.0, |a| max as f64 - a as f64),
        min_before,
        min_after,
        shape: Shape::Other,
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
    let shallowest = |s: &[f32]| s.iter().copied().reduce(f32::min);
    let mut m = measures_from(n, k, pres[0], pres[n - 1], pmin, pmax, shallowest(&pres[..k]), shallowest(&pres[k + 1..]));
    set_shape(&mut m, cfg);
    Some(m)
}

/// Classify a record from its measures at the given settings.
pub fn set_shape(m: &mut Measures, cfg: &UpcastConfig) {
    m.shape = Shape::Other;
    let span = m.span();
    if span <= 0.0 {
        return;
    }
    let need = (cfg.min_rise * span).max(cfg.min_dbar);
    // A pass has at least one level, whatever min_levels says.
    let levels = cfg.min_levels.max(1);
    let tail_up = m.n_after >= levels && m.rise >= need;
    let head_down = m.k >= levels && m.descent >= need;
    m.shape = if head_down && tail_up {
        Shape::FullCast { k: m.k }
    } else {
        let down = !tail_up && m.first < m.max;
        let up = !head_down && m.last < m.max;
        match (down, up) {
            (true, false) => Shape::Down,
            (false, true) => Shape::Up,
            // Neither, or a short record that fits both (deepest in the middle,
            // too few levels on either side to tell): leave it alone.
            _ => Shape::Other,
        }
    };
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
    /// A full cast in one record or split over records, kept whole because
    /// temperature or salinity has valid values only in the upcast.
    KeptWhole,
    /// A downcast and an upcast in separate records that the pressures do not
    /// tell apart (the upcast stored going down), split by the records'
    /// direction marks: `A` records are the upcast.
    SplitByMark,
}

impl CastCase {
    pub fn as_str(self) -> &'static str {
        match self {
            CastCase::OneRecord => "one_record",
            CastCase::SplitRecords => "split_records",
            CastCase::UpOnly => "up_only",
            CastCase::KeptWhole => "kept_whole",
            CastCase::SplitByMark => "split_by_mark",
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
    /// A record of a cast kept whole: dropping the upcast would leave no valid
    /// temperature or salinity in the cast.
    KeptWhole,
    /// An `A` record of a cast split by the direction marks: the upcast.
    MarkUp,
    /// A `D` record of a cast split by the direction marks: the downcast.
    MarkDown,
}

impl Outcome {
    pub fn as_str(self) -> &'static str {
        match self {
            Outcome::Sorted => "sorted",
            Outcome::Trimmed => "trimmed",
            Outcome::Dropped => "dropped",
            Outcome::KeptDown => "kept_down",
            Outcome::KeptUpOnly => "kept_up_only",
            Outcome::KeptWhole => "kept_whole",
            Outcome::MarkUp => "mark_up",
            Outcome::MarkDown => "mark_down",
        }
    }

    pub fn parse(s: &str) -> Option<Outcome> {
        [
            Outcome::Sorted,
            Outcome::Trimmed,
            Outcome::Dropped,
            Outcome::KeptDown,
            Outcome::KeptUpOnly,
            Outcome::KeptWhole,
            Outcome::MarkUp,
            Outcome::MarkDown,
        ]
        .into_iter()
            .find(|o| o.as_str() == s)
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
    /// Stored rows after the deepest level: the rows a trim drops.
    pub n_rows_after: usize,
    pub m: Measures,
    pub valid: Valid,
    pub outcome: Outcome,
    /// The record's direction mark (`A`, `D`, `U`, or `""` for none).
    pub direction: String,
}

/// Records counted by `(platform_code, direction, stored, class)`: the mark,
/// the stored order ([`stored_order`]) and the class at the settings
/// ([`Measures::class`], or `no_pres`).
pub type DirectionTally = BTreeMap<(String, String, &'static str, &'static str), u64>;

/// Records counted by `(filename, platform_code)` and mark, in the order of
/// [`FILE_MARKS`].
pub type DirectionFiles = BTreeMap<(String, String), [u64; 5]>;
/// The marks counted per file, as the reports write them.
pub const FILE_MARKS: [&str; 5] = ["A", "D", "U", MARK_FILL, MARK_NONE];

/// Everything the step found: the casts handled and the records looked at.
#[derive(Debug, Default)]
pub struct Found {
    pub casts: Vec<CastRow>,
    pub measures: Vec<MeasureRow>,
    /// Every record, by direction mark against its pressures (`markpres` only:
    /// a recount sees only the measured records).
    pub directions: DirectionTally,
    /// Every record, by file and mark (`markpres` only).
    pub direction_files: DirectionFiles,
    /// The records whose stored order holds two or more passes (`markpres` only).
    pub passes: Vec<PassRow>,
    /// The records of every group whose records overlap in pressure (`markpres`
    /// only), with the part each one went to.
    pub splits: Vec<SplitRow>,
}

impl Found {
    pub fn extend(&mut self, o: Found) {
        self.casts.extend(o.casts);
        self.measures.extend(o.measures);
        for (k, v) in o.directions {
            *self.directions.entry(k).or_insert(0) += v;
        }
        for (k, v) in o.direction_files {
            let c = self.direction_files.entry(k).or_default();
            for (a, b) in c.iter_mut().zip(v) {
                *a += b;
            }
        }
        self.passes.extend(o.passes);
        self.splits.extend(o.splits);
    }
}

/// Which way a record is stored, by its first and last finite pressures (the
/// rule a reader would apply by eye): `down` when the last is deeper, `up` when
/// it is shallower, `flat` when they are equal (a single level too), `no_pres`
/// without a finite pressure.
pub fn stored_order(m: Option<&Measures>) -> &'static str {
    match m {
        None => "no_pres",
        Some(m) if m.last > m.first => "down",
        Some(m) if m.last < m.first => "up",
        Some(_) => "flat",
    }
}

/// Rows of one record, in stored order.
struct Record {
    profile_no: u32,
    rows: Vec<usize>,
    /// The direction mark of the record's first row.
    direction: String,
}

/// Valid (present, not NaN) temperature and salinity values among the levels
/// of a record that have a pressure: down to and including the deepest level
/// (`*_down`, what a trim keeps) and after it (`*_up`, what a trim drops).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Valid {
    pub temp_down: usize,
    pub temp_up: usize,
    pub psal_down: usize,
    pub psal_up: usize,
}

impl Valid {
    /// `[(down, up)]` for temperature and salinity.
    fn pairs(&self) -> [(usize, usize); 2] {
        [(self.temp_down, self.temp_up), (self.psal_down, self.psal_up)]
    }
}

/// One record of a group, as the decision sees it.
#[derive(Debug, Clone)]
pub struct RecInfo {
    pub profile_no: u32,
    /// Stored rows of the record.
    pub n_obs: usize,
    /// Stored rows after the deepest level (0 without a finite pressure).
    pub n_rows_after: usize,
    /// `None` for a record without a finite pressure.
    pub m: Option<Measures>,
    /// Valid temperature and salinity, before and after the deepest level.
    pub valid: Valid,
    /// The record's direction mark (`A`, `D`, `U`, or `""` for none). Reported
    /// only: the pressures alone decide.
    pub direction: String,
}

/// The group key shared by the records `concat` would join, kept apart by file.
#[derive(Debug, Clone)]
pub struct GroupMeta {
    pub filename: String,
    pub platform_code: String,
    pub ts_ms: Option<i64>,
    pub lon: f64,
    pub lat: f64,
}

/// Classify the records of one group at `cfg` (setting each one's shape) and
/// decide what happens to each. A trimmed full cast counts as down. A cast
/// whose kept levels would hold no valid temperature, or no valid salinity,
/// while its upcast does, is kept whole instead (see [`loses_a_variable`]).
pub fn decide(recs: &mut [RecInfo], cfg: &UpcastConfig) -> (Vec<Outcome>, Option<CastCase>) {
    let mut outcomes = vec![Outcome::Sorted; recs.len()];
    let mut shapes = Vec::with_capacity(recs.len());
    let mut trimmed = false;
    for (j, r) in recs.iter_mut().enumerate() {
        let shape = match r.m.as_mut() {
            Some(m) => {
                set_shape(m, cfg);
                m.shape
            }
            None => Shape::Other,
        };
        if let Shape::FullCast { .. } = shape {
            trimmed = true;
            outcomes[j] = Outcome::Trimmed;
            shapes.push(Shape::Down);
        } else {
            shapes.push(shape);
        }
    }
    let n_down = shapes.iter().filter(|s| **s == Shape::Down).count();
    let n_up = shapes.iter().filter(|s| **s == Shape::Up).count();
    let case = if n_down > 0 && n_up > 0 {
        for (j, s) in shapes.iter().enumerate() {
            if *s == Shape::Up {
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
    if matches!(case, Some(CastCase::OneRecord | CastCase::SplitRecords)) && loses_a_variable(recs, &outcomes) {
        for o in outcomes.iter_mut() {
            if matches!(o, Outcome::Trimmed | Outcome::Dropped | Outcome::KeptDown) {
                *o = Outcome::KeptWhole;
            }
        }
        return (outcomes, Some(CastCase::KeptWhole));
    }
    if case.is_none() && cfg.direction_split {
        return split_by_mark(recs, outcomes);
    }
    (outcomes, case)
}

/// A group the pressures leave alone, split by its records' direction marks when
/// it holds at least one `D` and one `A` record: `A` records are the upcast,
/// `D` records the downcast, the others (no mark, `U`) stay with the downcast.
/// Not split when either part would be left without valid temperature or
/// salinity that the other part has.
fn split_by_mark(recs: &[RecInfo], mut outcomes: Vec<Outcome>) -> (Vec<Outcome>, Option<CastCase>) {
    let has = |d: &str| recs.iter().any(|r| r.direction == d && r.m.is_some());
    if !(has("D") && has("A")) {
        return (outcomes, None);
    }
    let split: Vec<Outcome> = recs
        .iter()
        .map(|r| match (r.direction.as_str(), r.m.is_some()) {
            ("A", true) => Outcome::MarkUp,
            ("D", true) => Outcome::MarkDown,
            _ => Outcome::Sorted,
        })
        .collect();
    if loses_a_variable(recs, &split) || !separable(recs, &split) {
        return (outcomes, None);
    }
    outcomes = split;
    (outcomes, Some(CastCase::SplitByMark))
}

/// Whether the upcast of a decided cast can be kept as its own profile: it has
/// valid temperature, and valid salinity, wherever the downcast has some.
/// Otherwise `dropna` would drop the upcast profile, which the merged profile
/// kept, so the cast stays whole.
pub fn separable(recs: &[RecInfo], outcomes: &[Outcome]) -> bool {
    (0..2).all(|v| {
        let (mut down, mut up) = (0usize, 0usize);
        for (r, o) in recs.iter().zip(outcomes) {
            let (d, u) = r.valid.pairs()[v];
            match o {
                Outcome::Trimmed => {
                    down += d;
                    up += u;
                }
                Outcome::Dropped | Outcome::MarkUp => up += d + u,
                _ => down += d + u,
            }
        }
        !(down > 0 && up == 0)
    })
}

/// Whether dropping the upcast would leave the group without a variable that
/// it has: temperature or salinity with valid values in the levels to drop and
/// none in the levels kept. `dropna` would then drop the whole profile, so the
/// cast is better kept whole (both passes sorted together, as before 0.38).
fn loses_a_variable(recs: &[RecInfo], outcomes: &[Outcome]) -> bool {
    (0..2).any(|v| {
        let (mut kept, mut dropped) = (0usize, 0usize);
        for (r, o) in recs.iter().zip(outcomes) {
            let (down, up) = r.valid.pairs()[v];
            match o {
                Outcome::Trimmed => {
                    kept += down;
                    dropped += up;
                }
                Outcome::Dropped | Outcome::MarkUp => dropped += down + up,
                _ => kept += down + up,
            }
        }
        kept == 0 && dropped > 0
    })
}

/// Add one decided group to `found`: a [`MeasureRow`] per record when any record
/// has levels after its deepest (a group where none has can never be handled, at
/// any setting), and a [`CastRow`] when the group was handled. Every record's
/// direction mark is counted apart, in [`Found::directions`].
pub fn report_group(meta: &GroupMeta, recs: &[RecInfo], outcomes: &[Outcome], case: Option<CastCase>, found: &mut Found) {
    if recs.iter().any(|r| r.m.is_some_and(|m| m.n_after > 0)) {
        for (r, o) in recs.iter().zip(outcomes) {
            let Some(m) = r.m else { continue };
            found.measures.push(MeasureRow {
                filename: meta.filename.clone(),
                platform_code: meta.platform_code.clone(),
                profile_no: r.profile_no,
                ts_ms: meta.ts_ms,
                lon: meta.lon,
                lat: meta.lat,
                n_obs: r.n_obs,
                n_rows_after: r.n_rows_after,
                m,
                valid: r.valid,
                outcome: *o,
                direction: r.direction.clone(),
            });
        }
    }
    let Some(case) = case else { return };
    let (mut n_kept, mut n_dropped, mut pmin, mut pmax) = (0u64, 0u64, f32::INFINITY, f32::NEG_INFINITY);
    let mut dropped_profile_nos = Vec::new();
    for (r, o) in recs.iter().zip(outcomes) {
        match o {
            Outcome::Dropped | Outcome::MarkUp => {
                n_dropped += r.n_obs as u64;
                dropped_profile_nos.push(r.profile_no);
            }
            Outcome::Trimmed => {
                n_dropped += r.n_rows_after as u64;
                n_kept += (r.n_obs - r.n_rows_after) as u64;
                if let Some(m) = r.m {
                    pmin = pmin.min(m.min_before.map_or(m.max, |b| b.min(m.max)));
                    pmax = pmax.max(m.max);
                }
            }
            _ => {
                n_kept += r.n_obs as u64;
                if let Some(m) = r.m {
                    pmin = pmin.min(m.min);
                    pmax = pmax.max(m.max);
                }
            }
        }
    }
    // The upcast record: the trimmed record(s) of a full cast, or the up
    // records; the one that rises most.
    let upcast = recs
        .iter()
        .zip(outcomes)
        .filter(|(_, o)| {
            matches!(o, Outcome::Trimmed | Outcome::Dropped | Outcome::KeptUpOnly | Outcome::KeptWhole | Outcome::MarkUp)
        })
        .filter_map(|(r, _)| r.m)
        .max_by(|a, b| a.rise.partial_cmp(&b.rise).unwrap_or(std::cmp::Ordering::Equal));
    let mut profile_nos: Vec<u32> = recs.iter().map(|r| r.profile_no).collect();
    profile_nos.sort_unstable();
    dropped_profile_nos.sort_unstable();
    found.casts.push(CastRow {
        filename: meta.filename.clone(),
        platform_code: meta.platform_code.clone(),
        profile_nos,
        dropped_profile_nos,
        ts_ms: meta.ts_ms,
        lon: meta.lon,
        lat: meta.lat,
        case,
        n_kept,
        n_dropped,
        pres_min: pmin,
        pres_max: pmax,
        pres_deepest: recs.iter().filter_map(|r| r.m.map(|m| m.max)).fold(f32::NEG_INFINITY, f32::max),
        rise_dbar: upcast.map_or(f64::NAN, |m| m.rise),
        rise_share: upcast.map_or(f64::NAN, |m| m.rise_share()),
    });
}

/// The columns `markpres` adds to every row and `droppres` removes.
pub const COL_SRC_PROFILE_NO: &str = "src_profile_no";
pub const COL_SRC_OBSERVATION_NO: &str = "src_observation_no";
pub const COL_OUTCOME: &str = "upcast_outcome";
pub const COL_IS_UPCAST: &str = "is_upcast";
pub const MARK_COLUMNS: [&str; 4] = [COL_SRC_PROFILE_NO, COL_SRC_OBSERVATION_NO, COL_OUTCOME, COL_IS_UPCAST];
/// The source record's direction mark, which `markpres` (from 0.39) adds beside
/// the four columns above and `droppres` removes. Optional for `droppres`, so a
/// file marked by 0.38 is still accepted.
pub const COL_SRC_DIRECTION: &str = "src_direction";
/// The per-profile direction column written by `convert`: `A`, `D` or `U` as
/// stored, `""` for a fill cell, null when the file has no `DIRECTION` variable
/// (from 0.42; before, `""` for both).
pub const COL_DIRECTION: &str = "direction";
/// How the reports write a fill cell of the direction variable.
pub const MARK_FILL: &str = "fill";
/// How the reports write the mark of a file with no direction variable.
pub const MARK_NONE: &str = "none";

/// A row's direction mark as the reports write it: `A`, `D`, `U`, [`MARK_FILL`]
/// for `""`, or [`MARK_NONE`] for null (no variable in the file).
pub fn mark_label(v: Option<&str>) -> String {
    match v {
        None => MARK_NONE,
        Some("") => MARK_FILL,
        Some(m) => m,
    }
    .to_string()
}
/// Which pass each row belongs to, from the stored order ([`Pass`]): written by
/// `markpres` (from 0.41), keyed on by `concat convert` (an `up` row joins only
/// other `up` rows), and removed by `markpass`.
pub const COL_SRC_PASS: &str = "src_pass";

/// The part of its group a row's record went to (0.43 on): 0 for the records
/// joined with the group's first record, 1, 2, ... for records that overlap
/// them in pressure ([`assign_parts`]). Written by `markpres`, keyed on by
/// `concat convert` (each part is a profile of its own, numbered after the
/// platform's other profiles), and removed by `markpass`.
pub const COL_SRC_PART: &str = "src_part";

/// The value of [`COL_SRC_PASS`] for one row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pass {
    /// A downcast, or a record with no sign of a second pass.
    Down,
    /// The upcast of a cast `markpres` separates (or of a group of up records
    /// only): `concat` makes it a profile of its own.
    Up,
    /// A record whose stored order holds two or more passes it cannot separate
    /// (test 1 of [`crate::passes`]).
    Mixed,
    /// A full cast kept whole: as one profile, both passes are sorted together.
    /// `markpass` marks it mixed, except in drop mode where its upcast is
    /// dropped (outcome other than `kept_whole`), leaving the downcast.
    Whole,
}

impl Pass {
    pub fn as_str(self) -> &'static str {
        match self {
            Pass::Down => "down",
            Pass::Up => "up",
            Pass::Mixed => "mixed",
            Pass::Whole => "whole",
        }
    }

    pub fn parse(s: &str) -> Option<Pass> {
        [Pass::Down, Pass::Up, Pass::Mixed, Pass::Whole].into_iter().find(|p| p.as_str() == s)
    }
}

/// A record whose stored order holds two or more passes (test 1), for
/// `<prefix>.passes.tsv`.
#[derive(Debug, Clone)]
pub struct PassRow {
    pub filename: String,
    pub platform_code: String,
    pub profile_no: u32,
    pub ts_ms: Option<i64>,
    pub lon: f64,
    pub lat: f64,
    pub n_pres: usize,
    pub pres_min: f32,
    pub pres_max: f32,
    pub passes: Vec<crate::passes::Dir>,
    pub outcome: Outcome,
    pub direction: String,
}

/// Per-row marks for one frame, in its row order.
#[derive(Debug, Default)]
pub struct Marks {
    /// The level is to be dropped: after the deepest level of a trimmed record,
    /// or any level of a dropped record.
    pub is_upcast: Vec<bool>,
    /// The outcome of the row's record.
    pub outcome: Vec<Outcome>,
    /// The pass the row belongs to.
    pub pass: Vec<Pass>,
    /// The part of its group the row's record went to ([`COL_SRC_PART`]).
    pub part: Vec<u32>,
}

/// Detect full casts in `df` (rows in stored order; whole files, so every record
/// of a group is present) and mark them. `df` needs `platform_code`,
/// `profile_no`, `profile_timestamp`, `longitude`, `latitude` and `pres`, and
/// optionally `filename`. Returns the per-row marks, one [`CastRow`] per handled
/// cast and one [`MeasureRow`] per record looked at. With [`UpcastMode::Keep`],
/// no cast is found or separated; the records whose stored order holds two or
/// more passes are still marked [`Pass::Mixed`].
pub fn mark(df: &DataFrame, cfg: &UpcastConfig) -> Result<(Marks, Found), Box<dyn Error>> {
    let h = df.height();
    let mut marks = Marks {
        is_upcast: vec![false; h],
        outcome: vec![Outcome::Sorted; h],
        pass: vec![Pass::Down; h],
        part: vec![0; h],
    };
    if h == 0 {
        return Ok((marks, Found::default()));
    }
    let find_casts = cfg.mode != UpcastMode::Keep;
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
    // Temperature and salinity, only to know where they have valid values; a
    // file without one counts as having none.
    let var = |name: &str| -> Result<Series, Box<dyn Error>> {
        Ok(match df.column(name) {
            Ok(c) => c.cast(&DataType::Float64)?,
            Err(_) => Series::full_null(name.into(), h, &DataType::Float64),
        })
    };
    let (temp_s, psal_s) = (var("temp")?, var("psal")?);
    let (temp, psal) = (temp_s.f64()?, psal_s.f64()?);
    let ok = |c: &Float64Chunked, r: usize| c.get(r).is_some_and(|v| !v.is_nan());
    // The direction marks (reported, never used to decide); none without the column.
    let dir_s = match df.column(COL_DIRECTION) {
        Ok(c) => c.cast(&DataType::String)?,
        Err(_) => Series::full_null(COL_DIRECTION.into(), h, &DataType::String),
    };
    let dir = dir_s.str()?;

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
                groups[g].1.push(Record { profile_no: n, rows: Vec::new(), direction: mark_label(dir.get(i)) });
                (g, groups[g].1.len() - 1)
            }),
        };
        last = Some(at);
        groups[at.0].1[at.1].rows.push(i);
    }

    let mut found = Found::default();
    for ((f, p, t, lo, la), records) in &groups {
        // Measure each record; `cut` is the row of its deepest level.
        let mut recs = Vec::with_capacity(records.len());
        let mut cuts = Vec::with_capacity(records.len());
        let mut multi = Vec::with_capacity(records.len());
        for rec in records {
            let finite: Vec<(usize, f32)> = rec
                .rows
                .iter()
                .filter_map(|&r| pres.get(r).filter(|v| v.is_finite()).map(|v| (r, v)))
                .collect();
            let vals: Vec<f32> = finite.iter().map(|&(_, v)| v).collect();
            let m = measure(&vals, cfg);
            let cut = m.map(|m| finite[m.k].0);
            // Test 1: two or more passes in the stored order.
            let passes = crate::passes::stored_passes(&vals, cfg);
            multi.push(crate::passes::is_multi_pass(&passes).then_some(passes));
            // Every stored row after the deepest level (missing pressures there too).
            let n_rows_after = cut.map_or(0, |c| rec.rows.iter().filter(|&&r| r > c).count());
            let mut valid = Valid::default();
            if let Some(m) = m {
                for (i, &(r, _)) in finite.iter().enumerate() {
                    let (t, s) = (ok(temp, r) as usize, ok(psal, r) as usize);
                    if i <= m.k {
                        valid.temp_down += t;
                        valid.psal_down += s;
                    } else {
                        valid.temp_up += t;
                        valid.psal_up += s;
                    }
                }
            }
            recs.push(RecInfo {
                profile_no: rec.profile_no,
                n_obs: rec.rows.len(),
                n_rows_after,
                m,
                valid,
                direction: rec.direction.clone(),
            });
            cuts.push(cut);
        }
        let meta = GroupMeta {
            filename: f.clone(),
            platform_code: p.clone(),
            ts_ms: *t,
            lon: f64::from_bits(*lo),
            lat: f64::from_bits(*la),
        };
        let (outcomes, case) = if find_casts {
            decide(&mut recs, cfg)
        } else {
            (vec![Outcome::Sorted; recs.len()], None)
        };
        // Both parts of a separated cast keep their variables, or it stays whole.
        let apart = separable(&recs, &outcomes);
        for r in &recs {
            let class = r.m.as_ref().map_or("no_pres", Measures::class);
            *found.directions.entry((p.clone(), r.direction.clone(), stored_order(r.m.as_ref()), class)).or_insert(0) += 1;
            if let Some(k) = FILE_MARKS.iter().position(|m| *m == r.direction) {
                found.direction_files.entry((f.clone(), p.clone())).or_default()[k] += 1;
            }
        }
        for (((rec, info), o), (cut, mp)) in records.iter().zip(&recs).zip(&outcomes).zip(cuts.iter().zip(&multi)) {
            for &r in &rec.rows {
                marks.outcome[r] = *o;
            }
            match (o, cut) {
                (Outcome::Trimmed, Some(c)) => rec.rows.iter().filter(|&&r| r > *c).for_each(|&r| marks.is_upcast[r] = true),
                (Outcome::Dropped | Outcome::MarkUp, _) => rec.rows.iter().for_each(|&r| marks.is_upcast[r] = true),
                _ => {}
            }
            let whole_or = |p: Pass| if apart { p } else { Pass::Whole };
            for &r in &rec.rows {
                marks.pass[r] = if mp.is_some() {
                    Pass::Mixed
                } else {
                    match (o, cut) {
                        (Outcome::Trimmed, Some(c)) => whole_or(if r > *c { Pass::Up } else { Pass::Down }),
                        (Outcome::Dropped | Outcome::MarkUp, _) => whole_or(Pass::Up),
                        (Outcome::KeptDown | Outcome::MarkDown | Outcome::Trimmed, _) => whole_or(Pass::Down),
                        (Outcome::KeptWhole, _) => Pass::Whole,
                        (Outcome::KeptUpOnly, _) => Pass::Up,
                        (Outcome::Sorted, _) => Pass::Down,
                    }
                };
            }
            if let (Some(passes), Some(m)) = (mp, info.m) {
                found.passes.push(PassRow {
                    filename: meta.filename.clone(),
                    platform_code: meta.platform_code.clone(),
                    profile_no: rec.profile_no,
                    ts_ms: meta.ts_ms,
                    lon: meta.lon,
                    lat: meta.lat,
                    n_pres: m.n,
                    pres_min: m.min,
                    pres_max: m.max,
                    passes: passes.clone(),
                    outcome: *o,
                    direction: rec.direction.clone(),
                });
            }
        }
        if cfg.split_records && records.len() > 1 {
            split_group(&meta, records, &mut marks, pres, temp, psal, &mut found);
        }
        if find_casts {
            report_group(&meta, &recs, &outcomes, case, &mut found);
        }
    }
    Ok((marks, found))
}

/// Whether two records' levels overlap in pressure: a level of one lies strictly
/// between the shallowest and deepest level of the other, or both span the same
/// range. Ranges that only touch (a top and a bottom record sharing the boundary
/// level) do not overlap.
pub fn overlaps(a: &[f32], b: &[f32]) -> bool {
    let range = |v: &[f32]| v.iter().fold((f32::INFINITY, f32::NEG_INFINITY), |(lo, hi), &p| (lo.min(p), hi.max(p)));
    let ((alo, ahi), (blo, bhi)) = (range(a), range(b));
    if a.is_empty() || b.is_empty() {
        return false;
    }
    (alo == blo && ahi == bhi)
        || a.iter().any(|&p| p > blo && p < bhi)
        || b.iter().any(|&p| p > alo && p < ahi)
}

/// Split the records of one pass of a group into parts that are pieces of one
/// cast. Records are taken in stored order; each joins the first part none of
/// whose records it [`overlaps`], or starts a new part. Returns each record's
/// part (0 for the part of the first record). Records without a finite
/// pressure (empty slices) join part 0.
pub fn assign_parts(levels: &[Vec<f32>]) -> Vec<u32> {
    let mut parts: Vec<Vec<usize>> = Vec::new();
    let mut out = vec![0u32; levels.len()];
    for (j, l) in levels.iter().enumerate() {
        if l.is_empty() {
            continue;
        }
        match parts.iter().position(|p| p.iter().all(|&k| !overlaps(l, &levels[k]))) {
            Some(i) => {
                parts[i].push(j);
                out[j] = i as u32;
            }
            None => {
                parts.push(vec![j]);
                out[j] = (parts.len() - 1) as u32;
            }
        }
    }
    out
}

/// What happened to a group whose records overlap in pressure.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SplitCase {
    /// The parts become profiles of their own.
    Split,
    /// Kept as one profile: a part would have no valid temperature, or no valid
    /// salinity, that the others have, so `dropna` would drop it.
    KeptJoined,
}

impl SplitCase {
    pub fn as_str(self) -> &'static str {
        match self {
            SplitCase::Split => "split",
            SplitCase::KeptJoined => "kept_joined",
        }
    }
}

/// One record of a group whose records overlap in pressure, for
/// `<prefix>.records.tsv`.
#[derive(Debug, Clone)]
pub struct SplitRow {
    pub filename: String,
    pub platform_code: String,
    pub ts_ms: Option<i64>,
    pub lon: f64,
    pub lat: f64,
    /// `down` or `up`: which pass of the group (the upcast `markpres` separates
    /// is split apart from the rest).
    pub side: &'static str,
    pub profile_no: u32,
    pub part: u32,
    pub n_pres: usize,
    pub pres_min: f32,
    pub pres_max: f32,
    pub case: SplitCase,
}

/// Assign the parts of one group (see [`assign_parts`]), per pass: the rows
/// marked `up` and the others are split separately, as `concat` keeps them
/// apart anyway.
fn split_group(
    meta: &GroupMeta,
    records: &[Record],
    marks: &mut Marks,
    pres: &Float32Chunked,
    temp: &Float64Chunked,
    psal: &Float64Chunked,
    found: &mut Found,
) {
    let ok = |c: &Float64Chunked, r: usize| c.get(r).is_some_and(|v| !v.is_nan());
    for (side, up) in [("down", false), ("up", true)] {
        let rows: Vec<Vec<usize>> = records
            .iter()
            .map(|rec| rec.rows.iter().copied().filter(|&r| (marks.pass[r] == Pass::Up) == up).collect())
            .collect();
        let levels: Vec<Vec<f32>> = rows
            .iter()
            .map(|rs| rs.iter().filter_map(|&r| pres.get(r).filter(|v| v.is_finite())).collect())
            .collect();
        if levels.iter().filter(|l| !l.is_empty()).count() < 2 {
            continue;
        }
        // Which of temperature and salinity each record holds (at a level with
        // a pressure).
        let vars: Vec<[bool; 2]> = rows
            .iter()
            .map(|rs| {
                let at = |c: &Float64Chunked| rs.iter().any(|&r| pres.get(r).is_some_and(|v| v.is_finite()) && ok(c, r));
                [at(temp), at(psal)]
            })
            .collect();
        // The records with the most variables take the parts first, so the
        // group's number (part 0) stays with a complete record, never with a
        // copy that `dropna` drops (one holding only another's pressures, or
        // only its temperature).
        let rank = |j: usize| vars[j].iter().filter(|&&v| v).count();
        let mut order: Vec<usize> = (0..rows.len()).collect();
        order.sort_by_key(|&j| std::cmp::Reverse(rank(j)));
        let ordered: Vec<Vec<f32>> = order.iter().map(|&j| levels[j].clone()).collect();
        let mut parts = vec![0u32; rows.len()];
        for (k, p) in assign_parts(&ordered).into_iter().enumerate() {
            parts[order[k]] = p;
        }
        let n_parts = parts.iter().max().map_or(0, |m| m + 1) as usize;
        if n_parts < 2 {
            continue;
        }
        // `dropna` drops a part that lacks temperature or salinity. When no part
        // holds every variable the group has (a temperature record and a
        // salinity record of one cast), splitting would lose the cast: keep the
        // group joined. Otherwise the complete part keeps the data, and the
        // incomplete ones are copies `dropna` may drop.
        let mut has = vec![[false; 2]; n_parts];
        for (j, &p) in parts.iter().enumerate() {
            has[p as usize][0] |= vars[j][0];
            has[p as usize][1] |= vars[j][1];
        }
        let group = [has.iter().any(|h| h[0]), has.iter().any(|h| h[1])];
        let loses = !has.iter().any(|h| (0..2).all(|v| h[v] || !group[v]));
        let case = if loses { SplitCase::KeptJoined } else { SplitCase::Split };
        for (j, (rs, l)) in rows.iter().zip(&levels).enumerate() {
            if case == SplitCase::Split {
                rs.iter().for_each(|&r| marks.part[r] = parts[j]);
            }
            if l.is_empty() {
                continue;
            }
            found.splits.push(SplitRow {
                filename: meta.filename.clone(),
                platform_code: meta.platform_code.clone(),
                ts_ms: meta.ts_ms,
                lon: meta.lon,
                lat: meta.lat,
                side,
                profile_no: records[j].profile_no,
                part: parts[j],
                n_pres: l.len(),
                pres_min: l.iter().copied().fold(f32::INFINITY, f32::min),
                pres_max: l.iter().copied().fold(f32::NEG_INFINITY, f32::max),
                case,
            });
        }
    }
}

/// Write `<prefix>.records.tsv`: one row per record of every group whose
/// records overlap in pressure, with the part it went to.
pub fn write_splits(prefix: &Path, rows: &mut [SplitRow]) -> Result<(), Box<dyn Error>> {
    rows.sort_by(|a, b| {
        (&a.platform_code, &a.filename, a.ts_ms, a.side, a.profile_no).cmp(&(&b.platform_code, &b.filename, b.ts_ms, b.side, b.profile_no))
    });
    let mut f = create(&with_suffix(prefix, ".records.tsv"))?;
    writeln!(
        f,
        "filename\tplatform_code\tprofile_timestamp\tlongitude\tlatitude\tpass\tprofile_no\tpart\tn_pres\tpres_min\tpres_max\tcase"
    )?;
    for r in rows.iter() {
        writeln!(
            f,
            "{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}",
            r.filename,
            r.platform_code,
            fmt_ts(r.ts_ms),
            r.lon,
            r.lat,
            r.side,
            r.profile_no,
            r.part,
            r.n_pres,
            r.pres_min,
            r.pres_max,
            r.case.as_str(),
        )?;
    }
    f.flush()?;
    Ok(())
}

/// The columns [`recount`] needs from a measures TSV.
const RECOUNT_COLUMNS: [&str; 21] = [
    "filename", "platform_code", "profile_no", "profile_timestamp", "longitude", "latitude", "n_obs", "n_pres",
    "pres_first", "pres_last", "pres_min", "pres_max", "deepest_index", "n_after", "pres_min_before",
    "pres_min_after", "n_rows_after", "n_temp_down", "n_temp_up", "n_psal_down", "n_psal_up",
];

/// Decide the records of a measures TSV (`<prefix>.measures.tsv`, written by
/// `markpres --upcast-report`) again at `cfg`, without marking again.
///
/// The measures do not depend on the settings, and the TSV holds every record
/// of every group that could be handled at some setting, so the result is the
/// same as `markpres` at `cfg` would report. Only the settings change: the TSV
/// must come from `markpres` with `--upcast drop`.
pub fn recount(measures_tsv: &Path, cfg: &UpcastConfig) -> Result<Found, Box<dyn Error>> {
    let text = std::fs::read_to_string(measures_tsv)
        .map_err(|e| format!("Cannot read {}: {}", measures_tsv.display(), e))?;
    let mut lines = text.lines();
    let header: Vec<&str> = lines.next().unwrap_or("").split('\t').collect();
    let mut idx = [0usize; RECOUNT_COLUMNS.len()];
    for (slot, name) in idx.iter_mut().zip(RECOUNT_COLUMNS) {
        *slot = header.iter().position(|h| *h == name).ok_or_else(|| {
            format!(
                "{} has no `{}` column: it was written by an older ctddump. Run markpres \
                 --upcast-report with this version to write measures that can be recounted.",
                measures_tsv.display(),
                name
            )
        })?;
    }
    let bad = |line: usize, col: &str, v: &str| format!("{}:{}: bad {} `{}`", measures_tsv.display(), line, col, v);
    // Optional: a TSV from 0.38 has no direction marks.
    let dir_idx = header.iter().position(|h| *h == COL_DIRECTION);

    type GroupKey = (String, String, String, u64, u64);
    let mut groups: Vec<(GroupMeta, Vec<RecInfo>)> = Vec::new();
    let mut index: HashMap<GroupKey, usize> = HashMap::new();
    for (i, line) in lines.enumerate() {
        if line.is_empty() {
            continue;
        }
        let ln = i + 2;
        let fields: Vec<&str> = line.split('\t').collect();
        let get = |c: usize| -> Result<&str, String> {
            fields.get(idx[c]).copied().ok_or_else(|| format!("{}:{}: too few fields", measures_tsv.display(), ln))
        };
        fn num<T: std::str::FromStr>(v: &str) -> Option<T> {
            v.parse().ok()
        }
        let opt_f32 = |c: usize| -> Result<Option<f32>, String> {
            let v = get(c)?;
            if v.is_empty() { Ok(None) } else { num(v).map(Some).ok_or_else(|| bad(ln, RECOUNT_COLUMNS[c], v)) }
        };
        let req = |c: usize| -> Result<&str, String> { get(c) };
        macro_rules! parse {
            ($c:expr, $t:ty) => {{
                let v = req($c)?;
                num::<$t>(v).ok_or_else(|| bad(ln, RECOUNT_COLUMNS[$c], v))?
            }};
        }
        let ts_txt = req(3)?;
        let lon: f64 = parse!(4, f64);
        let lat: f64 = parse!(5, f64);
        let key: GroupKey = (req(0)?.to_string(), req(1)?.to_string(), ts_txt.to_string(), lon.to_bits(), lat.to_bits());
        let g = match index.get(&key) {
            Some(&g) => g,
            None => {
                let ts_ms = if ts_txt.is_empty() {
                    None
                } else {
                    Some(
                        chrono::NaiveDateTime::parse_from_str(ts_txt, "%Y-%m-%d %H:%M:%S%.f")
                            .map_err(|_| bad(ln, "profile_timestamp", ts_txt))?
                            .and_utc()
                            .timestamp_millis(),
                    )
                };
                let meta = GroupMeta { filename: key.0.clone(), platform_code: key.1.clone(), ts_ms, lon, lat };
                groups.push((meta, Vec::new()));
                index.insert(key, groups.len() - 1);
                groups.len() - 1
            }
        };
        let m = measures_from(
            parse!(7, usize),
            parse!(12, usize),
            parse!(8, f32),
            parse!(9, f32),
            parse!(10, f32),
            parse!(11, f32),
            opt_f32(14)?,
            opt_f32(15)?,
        );
        groups[g].1.push(RecInfo {
            profile_no: parse!(2, u32),
            n_obs: parse!(6, usize),
            n_rows_after: parse!(16, usize),
            m: Some(m),
            valid: Valid {
                temp_down: parse!(17, usize),
                temp_up: parse!(18, usize),
                psal_down: parse!(19, usize),
                psal_up: parse!(20, usize),
            },
            direction: dir_idx.and_then(|c| fields.get(c)).map_or_else(String::new, |v| v.to_string()),
        });
    }
    let mut found = Found::default();
    for (meta, recs) in &mut groups {
        let (outcomes, case) = decide(recs, cfg);
        report_group(meta, recs, &outcomes, case, &mut found);
    }
    Ok(found)
}

// ── Reports ──────────────────────────────────────────────────────────────────

/// Per-platform counts for the platforms TSV.
#[derive(Default)]
struct PlatAgg {
    files: std::collections::BTreeSet<String>,
    n_one_record: u64,
    n_split_records: u64,
    n_up_only: u64,
    n_kept_whole: u64,
    n_split_by_mark: u64,
    n_records_dropped: u64,
    n_levels_dropped: u64,
    first: Option<i64>,
    last: Option<i64>,
}

pub(crate) fn with_suffix(prefix: &Path, suffix: &str) -> PathBuf {
    let mut s: OsString = prefix.as_os_str().to_owned();
    s.push(suffix);
    PathBuf::from(s)
}

pub(crate) fn fmt_ts(ts_ms: Option<i64>) -> String {
    ts_ms.and_then(DateTime::from_timestamp_millis).map(|dt| dt.naive_utc().to_string()).unwrap_or_default()
}

pub(crate) fn fmt_date(ts_ms: Option<i64>) -> String {
    ts_ms
        .and_then(DateTime::from_timestamp_millis)
        .map(|dt| dt.format("%Y-%m-%d").to_string())
        .unwrap_or_default()
}

pub(crate) fn join_u32(v: &[u32]) -> String {
    v.iter().map(|n| n.to_string()).collect::<Vec<_>>().join(",")
}

pub(crate) fn create(path: &Path) -> Result<std::io::BufWriter<std::fs::File>, Box<dyn Error>> {
    Ok(std::io::BufWriter::new(
        std::fs::File::create(path).map_err(|e| format!("Cannot create {}: {}", path.display(), e))?,
    ))
}

/// Format a share or dbar value: 4 decimals, empty for NaN.
pub(crate) fn fmt_f(v: f64) -> String {
    if v.is_finite() { format!("{v:.4}") } else { String::new() }
}

/// Write `<prefix>.summary.tsv`, `.profiles.tsv`, `.platforms.tsv` and, with
/// `measures`, `.measures.tsv`. The rows may be in any order; casts are written
/// sorted by platform, file, time and first record, measures by platform, file
/// and record. With `cfg`, the summary starts with the settings (`markpres`,
/// `upcast-recount`); without, it holds the counts only (`droppres`, which
/// counts what the marks say and does not know the settings).
pub fn write_reports(
    prefix: &Path,
    cfg: Option<&UpcastConfig>,
    found: &mut Found,
    measures: bool,
) -> Result<(), Box<dyn Error>> {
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

    if measures {
        write_measures(prefix, &mut found.measures)?;
    }
    let rows = &found.casts;

    let mut plats: BTreeMap<String, PlatAgg> = BTreeMap::new();
    for r in rows.iter() {
        let a = plats.entry(r.platform_code.clone()).or_default();
        a.files.insert(r.filename.clone());
        match r.case {
            CastCase::OneRecord => a.n_one_record += 1,
            CastCase::SplitRecords => a.n_split_records += 1,
            CastCase::UpOnly => a.n_up_only += 1,
            CastCase::KeptWhole => a.n_kept_whole += 1,
            CastCase::SplitByMark => a.n_split_by_mark += 1,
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
        "platform_code\tn_files\tn_one_record\tn_split_records\tn_up_only\tn_kept_whole\tn_records_dropped\tn_levels_dropped\tfirst_date\tlast_date\tn_split_by_mark"
    )?;
    for (code, a) in &plats {
        writeln!(
            f,
            "{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}",
            code,
            a.files.len(),
            a.n_one_record,
            a.n_split_records,
            a.n_up_only,
            a.n_kept_whole,
            a.n_records_dropped,
            a.n_levels_dropped,
            fmt_date(a.first),
            fmt_date(a.last),
            a.n_split_by_mark,
        )?;
    }
    f.flush()?;

    let count = |c: CastCase| rows.iter().filter(|r| r.case == c).count();
    let files: std::collections::BTreeSet<&str> = rows.iter().map(|r| r.filename.as_str()).collect();
    let mut f = create(&with_suffix(prefix, ".summary.tsv"))?;
    if cfg.is_some() {
        write!(f, "upcast\tmin_upcast_levels\tmin_upcast_rise\tmin_upcast_dbar\t")?;
    }
    writeln!(
        f,
        "n_one_record\tn_split_records\tn_up_only\tn_kept_whole\tn_records_dropped\tn_levels_dropped\tn_platforms\tn_files\tn_split_by_mark"
    )?;
    if let Some(cfg) = cfg {
        write!(f, "{}\t{}\t{}\t{}\t", cfg.mode.as_str(), cfg.min_levels, cfg.min_rise, cfg.min_dbar)?;
    }
    writeln!(
        f,
        "{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}",
        count(CastCase::OneRecord),
        count(CastCase::SplitRecords),
        count(CastCase::UpOnly),
        count(CastCase::KeptWhole),
        rows.iter().map(|r| r.dropped_profile_nos.len() as u64).sum::<u64>(),
        rows.iter().map(|r| r.n_dropped).sum::<u64>(),
        plats.len(),
        files.len(),
        count(CastCase::SplitByMark),
    )?;
    f.flush()?;
    Ok(())
}

/// Write `<prefix>.direction.tsv`: records by platform, direction mark ([`mark_label`]:
/// `fill` for a fill cell, `none` for a file with no direction variable),
/// stored order and class, one row per combination that occurs.
pub fn write_directions(prefix: &Path, tally: &DirectionTally) -> Result<(), Box<dyn Error>> {
    let mut f = create(&with_suffix(prefix, ".direction.tsv"))?;
    writeln!(f, "platform_code\tdirection\tstored\tclass\tn_records")?;
    for ((pc, dir, stored, class), n) in tally {
        writeln!(f, "{pc}\t{dir}\t{stored}\t{class}\t{n}")?;
    }
    f.flush()?;
    Ok(())
}

/// Write `<prefix>.direction_files.tsv`: per file and platform, whether the file
/// has a direction variable (`yes` when some record is not `none`) and its
/// records by mark.
pub fn write_direction_files(prefix: &Path, files: &DirectionFiles) -> Result<(), Box<dyn Error>> {
    let mut f = create(&with_suffix(prefix, ".direction_files.tsv"))?;
    writeln!(f, "filename\tplatform_code\tdirection_variable\tn_records\tn_a\tn_d\tn_u\tn_fill\tn_none")?;
    for ((file, pc), c) in files {
        let n: u64 = c.iter().sum();
        let has = if c[4] < n { "yes" } else { "no" };
        writeln!(f, "{file}\t{pc}\t{has}\t{n}\t{}\t{}\t{}\t{}\t{}", c[0], c[1], c[2], c[3], c[4])?;
    }
    f.flush()?;
    Ok(())
}

/// Write `<prefix>.passes.tsv`: the records whose stored order holds two or more
/// passes (test 1), sorted by platform, file and record, with their passes in
/// stored order (e.g. `down,down`).
pub fn write_passes(prefix: &Path, rows: &mut [PassRow]) -> Result<(), Box<dyn Error>> {
    rows.sort_by(|a, b| (&a.platform_code, &a.filename, a.profile_no).cmp(&(&b.platform_code, &b.filename, b.profile_no)));
    let mut f = create(&with_suffix(prefix, ".passes.tsv"))?;
    writeln!(
        f,
        "filename\tplatform_code\tprofile_no\tprofile_timestamp\tlongitude\tlatitude\tn_pres\tpres_min\tpres_max\t\
         passes\toutcome\tdirection"
    )?;
    for r in rows.iter() {
        let passes: Vec<&str> = r.passes.iter().map(|d| d.as_str()).collect();
        writeln!(
            f,
            "{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}",
            r.filename,
            r.platform_code,
            r.profile_no,
            fmt_ts(r.ts_ms),
            r.lon,
            r.lat,
            r.n_pres,
            r.pres_min,
            r.pres_max,
            passes.join(","),
            r.outcome.as_str(),
            r.direction,
        )?;
    }
    f.flush()?;
    Ok(())
}

/// Write `<prefix>.measures.tsv`, sorted by platform, file and record.
fn write_measures(prefix: &Path, ms: &mut [MeasureRow]) -> Result<(), Box<dyn Error>> {
    ms.sort_by(|a, b| (&a.platform_code, &a.filename, a.profile_no).cmp(&(&b.platform_code, &b.filename, b.profile_no)));
    let mut f = create(&with_suffix(prefix, ".measures.tsv"))?;
    writeln!(
        f,
        "filename\tplatform_code\tprofile_no\tprofile_timestamp\tlongitude\tlatitude\tn_obs\tn_pres\t\
         pres_first\tpres_last\tpres_min\tpres_max\tdeepest_index\tn_after\tdescent_dbar\tdescent_share\t\
         rise_dbar\trise_share\tclass\toutcome\tdirection\tpres_min_before\tpres_min_after\tn_rows_after\t\
         n_temp_down\tn_temp_up\tn_psal_down\tn_psal_up"
    )?;
    for r in ms.iter() {
        let m = &r.m;
        writeln!(
            f,
            "{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}",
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
            r.direction,
            m.min_before.map(|v| v.to_string()).unwrap_or_default(),
            m.min_after.map(|v| v.to_string()).unwrap_or_default(),
            r.n_rows_after,
            r.valid.temp_down,
            r.valid.temp_up,
            r.valid.psal_down,
            r.valid.psal_up,
        )?;
    }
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
