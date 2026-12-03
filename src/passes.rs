//! The tests that tell a profile holding two or more passes of a cast
//! (`mixed`) from a downcast or an upcast, the profile-level mark that
//! `markpass` writes ([`COL_CAST_PASS`], [`COL_MIXED_BY`]), and the severity of
//! a profile whose passes the file's direction marks do not describe
//! ([`COL_PASS_SEVERITY`], [`COL_PASS_REASON`], [`pass_issue`]).
//!
//! - **Test 1, `stored`** ([`stored_passes`]): the stored order of one source
//!   record, before the merge's sort. The pressures are cut at every turn where
//!   they go back by at least `h = max(R × span, D)`; a stretch between turns
//!   is a **pass** when it has at least `L` levels. `L`, `R` and `D` are the
//!   settings of the full-cast rule (`--min-upcast-levels`, `--min-upcast-rise`,
//!   `--min-upcast-dbar`). A record with two or more passes is mixed, except a
//!   plain downcast followed by an upcast, which is a full cast that `markpres`
//!   separates. Run by `markpres`, carried to `markpass` in `src_pass`.
//! - **Test 2, `repeat`** ([`repeats`]): after the sort, a level whose
//!   pressure equals the previous level's and whose temperature differs from it
//!   by at least `min_diff`. Marked when such levels are at least `min_share` of
//!   the levels with a finite temperature and at least `min_levels`. Not run
//!   on `up` profiles unless `up` is set: one upcast is one stored pass that
//!   test 1 has seen, and gliders sample their climbs so densely (steps of
//!   0.2 dbar against a 0.1 dbar resolution) that neighbours share a pressure.
//! - **Test 3, `zigzag`** ([`zigzag`]): after the sort, two passes on different
//!   pressure levels alternate, so each level sits off the line between its two
//!   neighbours, by turns on either side, while each pass on its own is smooth.
//!   Run on temperature and on salinity apart; a port of the reference in
//!   nrtqc-diff's `handoff_ctddump_mixed_passes.md` (A20), which set the
//!   defaults with a merge test.
//!
//! Tests 2 and 3 take the levels of one profile in row order (sorted by
//! pressure) with a finite pressure and a finite value of the variable, widened
//! from `f32` to `f64` as the reference reads them.

use crate::upcast::UpcastConfig;

/// The profile-level mark: `down`, `up` or `mixed` (the same on every row of a
/// profile). Written by `markpass`.
pub const COL_CAST_PASS: &str = "cast_pass";
/// For a `mixed` profile, the tests that found it, joined by `+` in the order
/// `stored`, `repeat`, `zigzag`, `branches`, `dense`; `""` otherwise. Written
/// by `markpass`.
pub const COL_MIXED_BY: &str = "mixed_by";

/// Values of [`COL_CAST_PASS`].
pub const PASS_DOWN: &str = "down";
pub const PASS_UP: &str = "up";
pub const PASS_MIXED: &str = "mixed";

/// Whether a user can tell the profile's passes apart from the file: `error`
/// (every `mixed` profile), `warning`, or `""`. Written by `markpass` (0.42 on).
pub const COL_PASS_SEVERITY: &str = "pass_severity";
/// Why, as the codes of [`REASONS`] joined by `+` in that order; `""` with no
/// severity. Written by `markpass` (0.42 on).
pub const COL_PASS_REASON: &str = "pass_reason";
/// Values of [`COL_PASS_SEVERITY`].
pub const SEVERITY_ERROR: &str = "error";
pub const SEVERITY_WARNING: &str = "warning";

/// Bits of the direction marks found on a profile's rows ([`dir_bit`]).
pub const DIR_NONE: u8 = 1;
pub const DIR_FILL: u8 = 2;
pub const DIR_U: u8 = 4;
pub const DIR_A: u8 = 8;
pub const DIR_D: u8 = 16;
/// The direction bits with their report labels, in report order.
pub const DIR_LABELS: [(u8, &str); 5] = [(DIR_A, "A"), (DIR_D, "D"), (DIR_U, "U"), (DIR_FILL, "fill"), (DIR_NONE, "none")];

/// The bit of one row's `direction`: null is a file with no direction variable,
/// `""` a fill cell (anything else unknown counts as a fill cell too).
pub fn dir_bit(v: Option<&str>) -> u8 {
    match v {
        None => DIR_NONE,
        Some("A") => DIR_A,
        Some("D") => DIR_D,
        Some("U") => DIR_U,
        Some(_) => DIR_FILL,
    }
}

/// The reason codes of [`COL_PASS_REASON`], by bit (bit `i` is `REASONS[i]`):
///
/// - errors, on `mixed` profiles: `no_variable` (a row from a file with no
///   direction variable), `fill` (a fill cell), `unknown` (a `U` mark),
///   `one_mark` (every row has the same `A` or the same `D`), `several_marks`
///   (two or more of `A`, `D`, `U`, fill and no variable);
/// - warnings, on `down` and `up` profiles: `several_marks`, `against_order`
///   (a `down` profile with an `A` row, an `up` profile with a `D` row),
///   `up_unmarked` (an `up` profile with no `A` or `D` row).
pub const REASONS: [&str; 7] =
    ["no_variable", "fill", "unknown", "one_mark", "several_marks", "against_order", "up_unmarked"];
pub const R_NO_VARIABLE: u8 = 1;
pub const R_FILL: u8 = 2;
pub const R_UNKNOWN: u8 = 4;
pub const R_ONE_MARK: u8 = 8;
pub const R_SEVERAL_MARKS: u8 = 16;
pub const R_AGAINST_ORDER: u8 = 32;
pub const R_UP_UNMARKED: u8 = 64;

/// The reasons ([`REASONS`] bits) of a profile with the direction bits `dirs`
/// ([`dir_bit`] of every row, or-ed): `mixed` gives the error reasons (at least
/// one), otherwise the warning reasons of an `up` or (`up` false) `down`
/// profile, possibly none.
pub fn pass_issue(mixed: bool, up: bool, dirs: u8) -> u8 {
    let several = dirs.count_ones() >= 2;
    let mut r = 0;
    if mixed {
        for (bit, reason) in [(DIR_NONE, R_NO_VARIABLE), (DIR_FILL, R_FILL), (DIR_U, R_UNKNOWN)] {
            if dirs & bit != 0 {
                r |= reason;
            }
        }
        if dirs == DIR_A || dirs == DIR_D {
            r |= R_ONE_MARK;
        }
        if several {
            r |= R_SEVERAL_MARKS;
        }
        return r;
    }
    if several {
        r |= R_SEVERAL_MARKS;
    }
    if (!up && dirs & DIR_A != 0) || (up && dirs & DIR_D != 0) {
        r |= R_AGAINST_ORDER;
    }
    if up && dirs & (DIR_A | DIR_D) == 0 {
        r |= R_UP_UNMARKED;
    }
    r
}

/// The severity of a profile with reasons `r` ([`pass_issue`]).
pub fn severity(mixed: bool, r: u8) -> &'static str {
    match (r, mixed) {
        (0, _) => "",
        (_, true) => SEVERITY_ERROR,
        (_, false) => SEVERITY_WARNING,
    }
}

/// [`COL_PASS_REASON`] for every combination of the reason bits.
pub fn reason_table() -> Vec<String> {
    (0..128u8)
        .map(|r| REASONS.iter().enumerate().filter(|(i, _)| r & (1 << i) != 0).map(|(_, n)| *n).collect::<Vec<_>>().join("+"))
        .collect()
}

/// The issue counts `markpass` reports, by name: profiles by severity, then by
/// severity and reason.
pub const ISSUE_COUNTS: [&str; 10] = [
    "n_error",
    "n_warning",
    "n_error_no_variable",
    "n_error_fill",
    "n_error_unknown",
    "n_error_one_mark",
    "n_error_several_marks",
    "n_warning_several_marks",
    "n_warning_against_order",
    "n_warning_up_unmarked",
];

/// The slots of [`ISSUE_COUNTS`] a profile counts in.
pub fn issue_slots(mixed: bool, r: u8) -> Vec<usize> {
    let mut v = Vec::new();
    if r == 0 {
        return v;
    }
    if mixed {
        v.push(0);
        for i in 0..5 {
            if r & (1 << i) != 0 {
                v.push(2 + i);
            }
        }
    } else {
        v.push(1);
        for (i, bit) in [R_SEVERAL_MARKS, R_AGAINST_ORDER, R_UP_UNMARKED].into_iter().enumerate() {
            if r & bit != 0 {
                v.push(7 + i);
            }
        }
    }
    v
}

/// Which way a pass goes: `Down` when pressure increases.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dir {
    Down,
    Up,
}

impl Dir {
    pub fn as_str(self) -> &'static str {
        match self {
            Dir::Down => "down",
            Dir::Up => "up",
        }
    }
}

/// The passes of one record, from its finite pressures in stored order.
///
/// The pressures are followed with a hysteresis of `h = max(min_rise × span,
/// min_dbar)`: a turn is registered at the running extreme once the pressure
/// has come back from it by at least `h`. Each stretch between turns (from one
/// turn's level to the next, the first starting where the pressure first moved
/// by `h`) has `end - start` levels; it is a pass when that is at least
/// `min_levels`. Shorter stretches, like the one or two levels of a jump back to
/// the surface, separate passes but are not one.
pub fn stored_passes(pres: &[f32], cfg: &UpcastConfig) -> Vec<Dir> {
    let n = pres.len();
    if n < 2 {
        return Vec::new();
    }
    let (mut lo, mut hi) = (pres[0], pres[0]);
    for &v in pres {
        lo = lo.min(v);
        hi = hi.max(v);
    }
    let span = hi as f64 - lo as f64;
    if span <= 0.0 {
        return Vec::new();
    }
    let h = (cfg.min_rise * span).max(cfg.min_dbar);
    let p = |i: usize| pres[i] as f64;
    // Turning points; `dir` is the current leg's direction (None before the
    // first move of h) and `ext` its running extreme.
    let mut piv: Vec<usize> = Vec::new();
    let mut dir: Option<Dir> = None;
    let (mut hi_i, mut lo_i, mut ext) = (0usize, 0usize, 0usize);
    for i in 1..n {
        match dir {
            None => {
                if p(i) > p(hi_i) {
                    hi_i = i;
                }
                if p(i) < p(lo_i) {
                    lo_i = i;
                }
                if p(hi_i) - p(lo_i) >= h {
                    if hi_i > lo_i {
                        piv.push(lo_i);
                        dir = Some(Dir::Down);
                        ext = hi_i;
                    } else {
                        piv.push(hi_i);
                        dir = Some(Dir::Up);
                        ext = lo_i;
                    }
                }
            }
            Some(Dir::Down) => {
                if p(i) >= p(ext) {
                    ext = i;
                } else if p(ext) - p(i) >= h {
                    piv.push(ext);
                    dir = Some(Dir::Up);
                    ext = i;
                }
            }
            Some(Dir::Up) => {
                if p(i) <= p(ext) {
                    ext = i;
                } else if p(i) - p(ext) >= h {
                    piv.push(ext);
                    dir = Some(Dir::Down);
                    ext = i;
                }
            }
        }
    }
    if dir.is_none() {
        return Vec::new();
    }
    piv.push(ext);
    let levels = cfg.min_levels.max(1);
    piv.windows(2)
        .filter(|w| w[1] - w[0] >= levels)
        .map(|w| if p(w[1]) > p(w[0]) { Dir::Down } else { Dir::Up })
        .collect()
}

/// Whether a record's passes make it mixed: two or more, other than a downcast
/// followed by an upcast (a full cast, which `markpres` separates).
pub fn is_multi_pass(passes: &[Dir]) -> bool {
    passes.len() >= 2 && passes != [Dir::Down, Dir::Up]
}

/// Settings of test 2.
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize)]
pub struct RepeatConfig {
    /// Smallest share of the levels (with a finite temperature) that repeat.
    pub min_share: f64,
    /// Fewest levels that repeat.
    pub min_levels: usize,
    /// Smallest temperature difference from the previous level, in °C.
    pub min_diff: f64,
    /// Run the test on `up` profiles too (off by default).
    pub up: bool,
}

pub const DEFAULT_REPEAT_MIN_SHARE: f64 = 0.1;
pub const DEFAULT_REPEAT_MIN_LEVELS: usize = 5;
pub const DEFAULT_REPEAT_MIN_DIFF: f64 = 0.01;

impl Default for RepeatConfig {
    fn default() -> Self {
        RepeatConfig {
            min_share: DEFAULT_REPEAT_MIN_SHARE,
            min_levels: DEFAULT_REPEAT_MIN_LEVELS,
            min_diff: DEFAULT_REPEAT_MIN_DIFF,
            up: false,
        }
    }
}

/// Test 2 on one profile's levels (finite pressure and temperature, row order):
/// the levels whose pressure equals the previous level's and whose temperature
/// differs from it by at least `min_diff`.
pub fn repeats(p: &[f64], t: &[f64], cfg: &RepeatConfig) -> usize {
    (1..p.len().min(t.len())).filter(|&i| p[i] == p[i - 1] && (t[i] - t[i - 1]).abs() >= cfg.min_diff).count()
}

/// Whether `n_repeat` repeated levels out of `n` mark the profile.
pub fn repeat_marked(n_repeat: usize, n: usize, cfg: &RepeatConfig) -> bool {
    n > 0 && n_repeat >= cfg.min_levels && n_repeat as f64 / n as f64 >= cfg.min_share
}

/// Settings of test 3.
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize)]
pub struct ZigzagConfig {
    /// Smallest offset of a zig (`a`), in the variable's unit.
    pub min_offset: f64,
    /// Fewest levels in a run (`m`).
    pub min_run: usize,
    /// Largest smoothness of a run (`c`).
    pub max_smoothness: f64,
}

pub const DEFAULT_ZIGZAG_MIN_OFFSET: f64 = 0.02;
pub const DEFAULT_ZIGZAG_MIN_RUN: usize = 10;
pub const DEFAULT_ZIGZAG_MAX_SMOOTHNESS: f64 = 0.5;

impl Default for ZigzagConfig {
    fn default() -> Self {
        ZigzagConfig {
            min_offset: DEFAULT_ZIGZAG_MIN_OFFSET,
            min_run: DEFAULT_ZIGZAG_MIN_RUN,
            max_smoothness: DEFAULT_ZIGZAG_MAX_SMOOTHNESS,
        }
    }
}

/// What test 3 found on one variable of one profile.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Zigzag {
    /// A run qualified: at least `min_run` levels and smoothness at most
    /// `max_smoothness`.
    pub marked: bool,
    /// The run reported: the longest qualifying run, or the longest run when
    /// none qualifies (0 when there is no zig).
    pub run_len: usize,
    /// That run's smoothness (NaN when it has no lag-2 offset).
    pub smoothness: f64,
}

/// numpy's `round(v, d)`: half to even at the scaled value.
fn np_round(v: f64, decimals: i32) -> f64 {
    let s = 10f64.powi(decimals);
    (v * s).round_ties_even() / s
}

/// The resolution of a profile's values: the smallest step between its
/// distinct values (rounded to 1e-6), rounded to 4 decimals, at least 1e-4;
/// 1e-4 when there are fewer than two distinct values.
pub fn resolution(x: &[f64]) -> f64 {
    let mut u: Vec<f64> = x.iter().map(|&v| np_round(v, 6)).collect();
    u.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    u.dedup();
    if u.len() < 2 {
        return 1e-4;
    }
    let step = u.windows(2).map(|w| w[1] - w[0]).fold(f64::INFINITY, f64::min);
    np_round(step, 4).max(1e-4)
}

/// The offset of each level from the pressure interpolation between the levels
/// `lag` before and after it; NaN where one is missing.
fn offset(x: &[f64], p: &[f64], lag: usize) -> Vec<f64> {
    let n = x.len();
    let mut out = vec![f64::NAN; n];
    if n < 2 * lag + 1 {
        return out;
    }
    for i in lag..n - lag {
        let (p0, p1) = (p[i - lag], p[i + lag]);
        let span = p1 - p0;
        let w = if span.abs() > 1e-9 { ((p[i] - p0) / span).clamp(0.0, 1.0) } else { 0.5 };
        out[i] = x[i] - (x[i - lag] * (1.0 - w) + x[i + lag] * w);
    }
    out
}

/// The median of a non-empty slice (the mean of the middle two for an even
/// length, as numpy).
fn median(v: &mut [f64]) -> f64 {
    v.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let n = v.len();
    if n % 2 == 1 { v[n / 2] } else { (v[n / 2 - 1] + v[n / 2]) / 2.0 }
}

/// Test 3 on one variable of one profile (levels with finite pressure and value,
/// row order), with `res` its [`resolution`].
pub fn zigzag(x: &[f64], p: &[f64], res: f64, cfg: &ZigzagConfig) -> Zigzag {
    let n = x.len().min(p.len());
    let (x, p) = (&x[..n], &p[..n]);
    let r = offset(x, p, 1);
    let r2 = offset(x, p, 2);
    let thr = cfg.min_offset.max(1.99 * res) - 1e-9;
    let ar: Vec<f64> = r.iter().map(|v| if v.is_nan() { 0.0 } else { v.abs() }).collect();
    let half = |i: usize| if i >= 1 && i + 1 < n { (x[i + 1] - x[i - 1]).abs() / 2.0 } else { f64::INFINITY };
    let z: Vec<bool> = (0..n).map(|i| ar[i] >= thr && ar[i] >= 0.25 * half(i)).collect();
    let mut best = Zigzag { marked: false, run_len: 0, smoothness: f64::NAN };
    let mut i = 0;
    while i < n {
        if !z[i] {
            i += 1;
            continue;
        }
        let start = i;
        i += 1;
        while i < n && z[i] && r[i] * r[i - 1] < 0.0 {
            i += 1;
        }
        let len = i - start;
        let mut c2: Vec<f64> = r2[start..i].iter().filter(|v| v.is_finite()).map(|v| v.abs()).collect();
        let smooth = if c2.is_empty() {
            f64::NAN
        } else {
            let mut a: Vec<f64> = ar[start..i].to_vec();
            median(&mut c2) / median(&mut a)
        };
        let qualifies = len >= cfg.min_run && smooth <= cfg.max_smoothness;
        let better = match (qualifies, best.marked) {
            (true, false) => true,
            (false, true) => false,
            _ => len > best.run_len,
        };
        if better {
            best = Zigzag { marked: qualifies, run_len: len, smoothness: smooth };
        }
    }
    best
}

/// Settings of test 4.
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize)]
pub struct BranchConfig {
    /// Levels in the running window that splits the branches.
    pub trend_levels: usize,
    /// Levels in a window the branches are measured over (a shorter profile is
    /// one window).
    pub window: usize,
    /// Levels between the starts of two windows.
    pub step: usize,
    /// Fewest levels (finite pressure and value) for the test to run.
    pub min_levels: usize,
    /// Smallest separation of the branches, in the variable's unit; at least
    /// twice the data's resolution.
    pub min_sep: f64,
    /// Branches closer than this many steps of the data's resolution are
    /// "close": noise on a coarse grid can look like them.
    pub close_steps: f64,
    /// Close branches mark a profile only when its pressure steps are at least
    /// this irregular ([`gap_irregularity`]), as merged passes step.
    pub close_irregularity: f64,
    /// Largest roughness of the branches, as a share of their separation.
    pub max_ratio: f64,
    /// Smallest share of level-to-level steps that change branch.
    pub min_switch: f64,
}

pub const DEFAULT_BRANCHES_TREND_LEVELS: usize = 7;
pub const DEFAULT_BRANCHES_WINDOW: usize = 40;
pub const DEFAULT_BRANCHES_STEP: usize = 10;
pub const DEFAULT_BRANCHES_MIN_LEVELS: usize = 15;
pub const DEFAULT_BRANCHES_MIN_SEP: f64 = 0.02;
pub const DEFAULT_BRANCHES_CLOSE_STEPS: f64 = 4.0;
pub const DEFAULT_BRANCHES_CLOSE_IRREGULARITY: f64 = 0.4;
pub const DEFAULT_BRANCHES_MAX_RATIO: f64 = 0.1;
pub const DEFAULT_BRANCHES_MIN_SWITCH: f64 = 0.45;

impl Default for BranchConfig {
    fn default() -> Self {
        BranchConfig {
            trend_levels: DEFAULT_BRANCHES_TREND_LEVELS,
            window: DEFAULT_BRANCHES_WINDOW,
            step: DEFAULT_BRANCHES_STEP,
            min_levels: DEFAULT_BRANCHES_MIN_LEVELS,
            min_sep: DEFAULT_BRANCHES_MIN_SEP,
            close_steps: DEFAULT_BRANCHES_CLOSE_STEPS,
            close_irregularity: DEFAULT_BRANCHES_CLOSE_IRREGULARITY,
            max_ratio: DEFAULT_BRANCHES_MAX_RATIO,
            min_switch: DEFAULT_BRANCHES_MIN_SWITCH,
        }
    }
}

/// What test 4 found on one variable of one profile: the window reported.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Branches {
    /// A window qualified.
    pub marked: bool,
    /// The reported window's separation (median offset of the upper branch
    /// from the midpoint minus that of the lower), NaN when no window could be
    /// measured.
    pub sep: f64,
    /// Its roughness (median offset of a branch level from the interpolation
    /// between its two branch neighbours) over its separation.
    pub ratio: f64,
    /// Its share of steps that change branch.
    pub switch: f64,
}

impl Default for Branches {
    fn default() -> Self {
        Branches { marked: false, sep: f64::NAN, ratio: f64::NAN, switch: f64::NAN }
    }
}

/// Test 4 on one variable of one profile (levels with finite pressure and
/// value, row order), with `res` its [`resolution`].
///
/// Two passes merged by pressure lie on two smooth curves, an upper and a lower
/// branch, whatever the order the levels of the two alternate in (one level of
/// each by turns, or one of one pass for two or three of the other). Around each
/// level a straight line is fitted (least squares, against pressure) to the
/// `trend_levels` levels; the level goes to the upper or lower branch by its
/// side of the midpoint between the largest and smallest offset from that line.
/// The line keeps a smooth cast with uneven steps in a gradient, or one
/// interpolated onto a grid (straight between kinks), from looking like two
/// branches; the midpoint, unlike a mean, does not lean to the pass with more
/// levels. In a
/// window of `window` levels (every `step` levels; the whole profile when it is
/// shorter), the branches are far apart (`sep` at least the larger of `min_sep`
/// and twice `res`), each is smooth on its own (`ratio` at most `max_ratio`),
/// and the levels change branch often (`switch` at least `min_switch`). Noise
/// has rough branches (`ratio` near 0.3), and a smooth profile has few branch
/// changes. The window reported is the qualifying one with the smallest
/// `ratio`, else the one with the smallest `ratio`.
pub fn branches(x: &[f64], p: &[f64], res: f64, irregularity: f64, cfg: &BranchConfig) -> Branches {
    let n = x.len().min(p.len());
    let (x, p) = (&x[..n], &p[..n]);
    let mut best = Branches::default();
    if n < cfg.min_levels.max(3) {
        return best;
    }
    // Midpoint of the running window, truncated at the ends.
    let h = cfg.trend_levels / 2;
    let e: Vec<f64> = (0..n)
        .map(|i| {
            let (a, b) = (i.saturating_sub(h), (i + h + 1).min(n));
            let (w, wp) = (&x[a..b], &p[a..b]);
            // The line through the window (least squares in pressure; flat
            // when the window has one pressure).
            let k = w.len() as f64;
            let pm = wp.iter().sum::<f64>() / k;
            let xm = w.iter().sum::<f64>() / k;
            let sxx: f64 = wp.iter().map(|q| (q - pm) * (q - pm)).sum();
            let slope =
                if sxx > 1e-12 { wp.iter().zip(w).map(|(q, v)| (q - pm) * (v - xm)).sum::<f64>() / sxx } else { 0.0 };
            let line = |j: usize| xm + slope * (wp[j] - pm);
            let (lo, hi) = (0..w.len())
                .map(|j| w[j] - line(j))
                .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), v| (lo.min(v), hi.max(v)));
            x[i] - line(i - a) - (lo + hi) / 2.0
        })
        .collect();
    let up: Vec<bool> = e.iter().map(|&v| v > 0.0).collect();
    // Offset of each level from the interpolation between its branch neighbours.
    let mut off = vec![f64::NAN; n];
    for side in [true, false] {
        let k: Vec<usize> = (0..n).filter(|&i| up[i] == side).collect();
        for w in k.windows(3) {
            let (i0, i1, i2) = (w[0], w[1], w[2]);
            let span = p[i2] - p[i0];
            let f = if span.abs() > 1e-9 { ((p[i1] - p[i0]) / span).clamp(0.0, 1.0) } else { 0.5 };
            off[i1] = (x[i1] - (x[i0] * (1.0 - f) + x[i2] * f)).abs();
        }
    }
    let win = cfg.window.max(3);
    let mut starts: Vec<usize> = if n <= win { vec![0] } else { (0..=n - win).step_by(cfg.step.max(1)).collect() };
    if n > win && !(n - win).is_multiple_of(cfg.step.max(1)) {
        starts.push(n - win);
    }
    let thr = cfg.min_sep.max(2.0 * res) - 1e-9;
    // Close branches need irregular pressure steps (0.43: one or two counts
    // of a 0.01 salinity flipping in a flat Baltic cast on a regular grid
    // looked like two passes).
    let close_ok = irregularity >= cfg.close_irregularity;
    let close = cfg.close_steps * res - 1e-9;
    for s in starts {
        let end = (s + win).min(n);
        let (mut eu, mut el): (Vec<f64>, Vec<f64>) = (Vec::new(), Vec::new());
        for i in s..end {
            if up[i] { eu.push(e[i]) } else { el.push(e[i]) }
        }
        if eu.len() < 3 || el.len() < 3 {
            continue;
        }
        let sep = median(&mut eu) - median(&mut el);
        let mut o: Vec<f64> = off[s..end].iter().copied().filter(|v| v.is_finite()).collect();
        if o.len() < 4 || sep <= 0.0 {
            continue;
        }
        let ratio = median(&mut o) / sep;
        let switch = (s + 1..end).filter(|&i| up[i] != up[i - 1]).count() as f64 / (end - s - 1) as f64;
        let qualifies = sep >= thr && ratio <= cfg.max_ratio && switch >= cfg.min_switch && (sep >= close || close_ok);
        let better = match (qualifies, best.marked) {
            (true, false) => true,
            (false, true) => false,
            _ => best.ratio.is_nan() || ratio < best.ratio,
        };
        if better {
            best = Branches { marked: qualifies, sep, ratio, switch };
        }
    }
    best
}

/// Settings of test 5.
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize)]
pub struct DenseConfig {
    /// Smallest density (distinct pressures per dbar) as a multiple of the
    /// platform's median.
    pub min_ratio: f64,
    /// Smallest irregularity of the pressure steps ([`gap_irregularity`]).
    pub min_irregularity: f64,
    /// Fewest distinct pressures for a profile to be tested.
    pub min_levels: usize,
    /// Fewest profiles in a platform's median (`down` after tests 1 to 4, at
    /// least 20 distinct pressures over at least 5 dbar).
    pub min_profiles: usize,
}

pub const DEFAULT_DENSE_MIN_RATIO: f64 = 1.5;
pub const DEFAULT_DENSE_MIN_IRREGULARITY: f64 = 0.5;
pub const DEFAULT_DENSE_MIN_LEVELS: usize = 40;
pub const DEFAULT_DENSE_MIN_PROFILES: usize = 20;
/// A profile counts in its platform's median density with at least this many
/// distinct pressures, over at least [`DENSE_BASE_MIN_SPAN`] dbar.
pub const DENSE_BASE_MIN_LEVELS: usize = 20;
pub const DENSE_BASE_MIN_SPAN: f64 = 5.0;
/// Steps per window of [`gap_irregularity`].
pub const GAP_WINDOW: usize = 20;

impl Default for DenseConfig {
    fn default() -> Self {
        DenseConfig {
            min_ratio: DEFAULT_DENSE_MIN_RATIO,
            min_irregularity: DEFAULT_DENSE_MIN_IRREGULARITY,
            min_levels: DEFAULT_DENSE_MIN_LEVELS,
            min_profiles: DEFAULT_DENSE_MIN_PROFILES,
        }
    }
}

/// The pressure measures of test 5 for one profile.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Spacing {
    /// Distinct finite pressures.
    pub n_distinct: usize,
    /// Their span, in dbar.
    pub span: f64,
    /// `(n_distinct - 1) / span`, NaN for a zero span.
    pub density: f64,
    /// [`gap_irregularity`] of the distinct pressures.
    pub irregularity: f64,
}

/// The distinct pressures of a profile, their density and irregularity.
/// Repeated pressures are test 2's; here only the pressures a profile reaches
/// count.
pub fn spacing(p: &[f64]) -> Spacing {
    let mut u: Vec<f64> = p.iter().copied().filter(|v| v.is_finite()).collect();
    u.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    u.dedup();
    let n = u.len();
    let span = if n > 0 { u[n - 1] - u[0] } else { 0.0 };
    Spacing {
        n_distinct: n,
        span,
        density: if span > 0.0 { (n - 1) as f64 / span } else { f64::NAN },
        irregularity: gap_irregularity(&u),
    }
}

/// How irregular the steps between sorted distinct pressures are: the median,
/// over windows of [`GAP_WINDOW`] steps (every half window), of the steps'
/// coefficient of variation (population standard deviation over mean); with
/// fewer steps, that of all steps (NaN under three). A cast steps down a
/// regular grid (near 0, 0.2 to 0.4 with heave); several passes merged step
/// irregularly (0.5 to 1). Windows keep a cast stored at two bin sizes regular.
pub fn gap_irregularity(u: &[f64]) -> f64 {
    let dp: Vec<f64> = u.windows(2).map(|w| w[1] - w[0]).collect();
    let cv = |d: &[f64]| {
        let m = d.iter().sum::<f64>() / d.len() as f64;
        if m > 0.0 {
            let var = d.iter().map(|v| (v - m) * (v - m)).sum::<f64>() / d.len() as f64;
            var.sqrt() / m
        } else {
            f64::NAN
        }
    };
    if dp.len() < GAP_WINDOW {
        return if dp.len() > 2 { cv(&dp) } else { f64::NAN };
    }
    let mut c: Vec<f64> =
        (0..=dp.len() - GAP_WINDOW).step_by(GAP_WINDOW / 2).map(|s| cv(&dp[s..s + GAP_WINDOW])).filter(|v| v.is_finite()).collect();
    if c.is_empty() { f64::NAN } else { median(&mut c) }
}

/// Whether a profile counts in its platform's median density.
pub fn dense_base(s: &Spacing) -> bool {
    s.n_distinct >= DENSE_BASE_MIN_LEVELS && s.span >= DENSE_BASE_MIN_SPAN && s.density.is_finite()
}

/// Test 5 on one profile, given its platform's median density (`None` when the
/// platform has fewer than `min_profiles` profiles in the median): denser than
/// the platform's usual casts by `min_ratio` and stepping irregularly. Returns
/// the density ratio (NaN without a median) and whether it marks the profile.
pub fn dense(s: &Spacing, platform_median: Option<f64>, cfg: &DenseConfig) -> (f64, bool) {
    let ratio = match platform_median {
        Some(m) if m > 0.0 => s.density / m,
        _ => return (f64::NAN, false),
    };
    let marked = s.n_distinct >= cfg.min_levels && ratio >= cfg.min_ratio && s.irregularity >= cfg.min_irregularity;
    (ratio, marked)
}

/// The median of a list (as numpy), NaN when empty.
pub fn median_of(mut v: Vec<f64>) -> f64 {
    if v.is_empty() { f64::NAN } else { median(&mut v) }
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
    fn one_downcast_is_one_pass() {
        assert_eq!(stored_passes(&ramp(1.0, 100.0, 50), &cfg()), vec![Dir::Down]);
        assert_eq!(stored_passes(&ramp(100.0, 1.0, 50), &cfg()), vec![Dir::Up]);
    }

    #[test]
    fn full_cast_is_down_up_and_not_multi() {
        let mut p = ramp(2.0, 200.0, 100);
        p.extend(ramp(190.0, 5.0, 60));
        let s = stored_passes(&p, &cfg());
        assert_eq!(s, vec![Dir::Down, Dir::Up]);
        assert!(!is_multi_pass(&s));
    }

    #[test]
    fn two_downcasts_in_a_row_are_mixed() {
        // DBFP:2910: down, a jump back to the surface, down again.
        let mut p = ramp(0.0, 1706.0, 1707);
        p.extend(ramp(0.0, 1843.0, 1844));
        let s = stored_passes(&p, &cfg());
        assert_eq!(s, vec![Dir::Down, Dir::Down]);
        assert!(is_multi_pass(&s));
    }

    #[test]
    fn stray_surface_level_is_one_pass() {
        // ARH190004:175: one surface level near the end.
        let mut p = ramp(0.2, 9.0, 44);
        p.push(0.1);
        p.push(9.1);
        assert_eq!(stored_passes(&p, &cfg()), vec![Dir::Down]);
    }

    #[test]
    fn short_second_pass_does_not_count() {
        // A second descent of four levels: under the five-level minimum.
        let mut p = ramp(1.0, 76.0, 12);
        p.extend(ramp(1.0, 70.0, 4));
        assert_eq!(stored_passes(&p, &cfg()), vec![Dir::Down]);
        let mut p = ramp(1.0, 76.0, 12);
        p.extend(ramp(1.0, 77.0, 63));
        assert!(is_multi_pass(&stored_passes(&p, &cfg())));
    }

    #[test]
    fn heave_is_not_a_turn() {
        let mut p = ramp(1.0, 100.0, 100);
        p[40] = p[36];
        p[70] = p[60];
        assert_eq!(stored_passes(&p, &cfg()), vec![Dir::Down]);
    }

    #[test]
    fn up_then_down_is_mixed() {
        let mut p = ramp(100.0, 1.0, 40);
        p.extend(ramp(2.0, 100.0, 40));
        let s = stored_passes(&p, &cfg());
        assert_eq!(s, vec![Dir::Up, Dir::Down]);
        assert!(is_multi_pass(&s));
    }

    #[test]
    fn yo_yo_is_mixed() {
        let mut p = ramp(1.0, 100.0, 30);
        p.extend(ramp(99.0, 2.0, 30));
        p.extend(ramp(3.0, 98.0, 30));
        assert_eq!(stored_passes(&p, &cfg()), vec![Dir::Down, Dir::Up, Dir::Down]);
    }

    #[test]
    fn constant_or_single_has_no_pass() {
        assert!(stored_passes(&[5.0], &cfg()).is_empty());
        assert!(stored_passes(&[5.0, 5.0, 5.0], &cfg()).is_empty());
        // Moves less than the 5 dbar floor.
        assert!(stored_passes(&ramp(1.0, 4.0, 20), &cfg()).is_empty());
    }

    #[test]
    fn repeats_count_only_differing_values() {
        let p = [1.0, 1.0, 2.0, 2.0, 3.0, 3.0];
        let t = [10.0, 10.005, 9.0, 9.5, 8.0, 7.0];
        assert_eq!(repeats(&p, &t, &RepeatConfig::default()), 2);
        assert!(!repeat_marked(4, 40, &RepeatConfig::default()));
        assert!(repeat_marked(5, 50, &RepeatConfig::default()));
        assert!(!repeat_marked(5, 51, &RepeatConfig::default()));
    }

    #[test]
    fn resolution_matches_reference() {
        assert_eq!(resolution(&[1.0]), 1e-4);
        assert!((resolution(&[1.0, 1.001, 1.003]) - 0.001).abs() < 1e-12);
        assert_eq!(resolution(&[1.0, 1.00001]), 1e-4);
        assert!((resolution(&[10.0, 10.1, 10.3]) - 0.1).abs() < 1e-12);
    }

    /// A smooth profile on `n` levels, 0.5 dbar apart.
    fn smooth(n: usize, shift: f64, offset: f64) -> (Vec<f64>, Vec<f64>) {
        let p: Vec<f64> = (0..n).map(|i| 1.0 + i as f64 + shift).collect();
        let x: Vec<f64> = p.iter().map(|&p| 15.0 - 10.0 * (p / 300.0) + offset).collect();
        (x, p)
    }

    /// Two passes merged by pressure: the second shifted half a level and by `d`.
    fn merged(n: usize, d: f64) -> (Vec<f64>, Vec<f64>) {
        let (x1, p1) = smooth(n, 0.0, 0.0);
        let (x2, p2) = smooth(n, 0.5, d);
        let mut v: Vec<(f64, f64)> = p1.into_iter().zip(x1).chain(p2.into_iter().zip(x2)).collect();
        v.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap());
        (v.iter().map(|t| t.1).collect(), v.iter().map(|t| t.0).collect())
    }

    #[test]
    fn interleaved_passes_are_marked() {
        let (x, p) = merged(100, 0.1);
        let z = zigzag(&x, &p, resolution(&x), &ZigzagConfig::default());
        assert!(z.marked, "{z:?}");
        assert!(z.run_len >= 190 && z.smoothness < 0.1, "{z:?}");
    }

    #[test]
    fn denser_smooth_profile_is_not_marked() {
        let (x, p) = merged(100, 0.0);
        assert!(!zigzag(&x, &p, resolution(&x), &ZigzagConfig::default()).marked);
    }

    #[test]
    fn passes_closer_than_a_are_not_marked() {
        let (x, p) = merged(100, 0.015);
        assert!(!zigzag(&x, &p, resolution(&x), &ZigzagConfig::default()).marked);
    }

    #[test]
    fn noise_is_not_marked() {
        // Sensor noise of a few mK: under `a`, so no level is a zig. (Strong
        // white noise, ±0.1 at every level, can be marked: the reference marks
        // it too, and the merge test bounds it through real single profiles.)
        let p: Vec<f64> = (0..400).map(|i| i as f64).collect();
        let mut s = 12345u64;
        let x: Vec<f64> = p
            .iter()
            .map(|&p| {
                s = s.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                let u = (s >> 33) as f64 / (1u64 << 31) as f64;
                15.0 - p / 100.0 + 0.01 * (u - 0.5)
            })
            .collect();
        let z = zigzag(&x, &p, resolution(&x), &ZigzagConfig::default());
        assert!(!z.marked && z.run_len == 0, "{z:?}");
    }

    /// Two passes merged by pressure at a ratio of 1 to `k`: the second has
    /// every `k`-th level of the first, shifted half its spacing, offset by `d`.
    fn uneven(n: usize, k: usize, d: f64) -> (Vec<f64>, Vec<f64>) {
        let (x1, p1) = smooth(n, 0.0, 0.0);
        let mut v: Vec<(f64, f64)> = p1.iter().copied().zip(x1).collect();
        for i in (0..n).step_by(k) {
            let p = p1[i] + k as f64 / 2.0;
            v.push((p, 15.0 - 10.0 * (p / 300.0) + d));
        }
        v.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap());
        (v.iter().map(|t| t.1).collect(), v.iter().map(|t| t.0).collect())
    }

    fn noisy(n: usize, amp: f64) -> (Vec<f64>, Vec<f64>) {
        let p: Vec<f64> = (0..n).map(|i| i as f64).collect();
        let mut s = 12345u64;
        let x = p
            .iter()
            .map(|&p| {
                s = s.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                let u = (s >> 33) as f64 / (1u64 << 31) as f64;
                15.0 - p / 100.0 + amp * (u - 0.5)
            })
            .collect();
        (x, p)
    }

    /// Values stored to 0.001, as real data are (a noiseless smooth profile has
    /// no meaningful resolution).
    fn stored(x: Vec<f64>) -> Vec<f64> {
        x.into_iter().map(|v| (v * 1000.0).round() / 1000.0).collect()
    }

    #[test]
    fn branches_mark_even_and_uneven_merges() {
        let c = BranchConfig::default();
        for (k, d) in [(1, 0.04), (2, 0.04), (3, 0.04), (2, 0.07), (3, 0.07)] {
            let (x, p) = if k == 1 { merged(100, d) } else { uneven(120, k, d) };
            let x = stored(x);
            let b = branches(&x, &p, resolution(&x), 1.0, &c);
            assert!(b.marked, "1:{k} at {d}: {b:?}");
            assert!(b.sep > 0.5 * d && b.sep < 2.0 * d, "1:{k} at {d}: {b:?}");
        }
    }

    #[test]
    fn branches_leave_smooth_and_noisy_profiles() {
        let c = BranchConfig::default();
        let (x, p) = smooth(200, 0.0, 0.0);
        assert!(!branches(&x, &p, resolution(&x), 1.0, &c).marked);
        // White noise of ±0.05 has rough branches.
        let (x, p) = noisy(300, 0.1);
        let b = branches(&x, &p, resolution(&x), 1.0, &c);
        assert!(!b.marked && b.ratio > 0.1, "{b:?}");
        // Passes closer than the minimum separation.
        let (x, p) = merged(100, 0.01);
        let x = stored(x);
        assert!(!branches(&x, &p, resolution(&x), 1.0, &c).marked);
        // Too few levels.
        let (x, p) = merged(5, 0.1);
        let b = branches(&x, &p, resolution(&x), 1.0, &c);
        assert!(!b.marked && b.sep.is_nan(), "{b:?}");
    }

    #[test]
    fn close_branches_need_irregular_pressure_steps() {
        // Two passes on a 0.01 grid, `k` steps apart, merged by pressure.
        let grid = |k: f64| -> (Vec<f64>, Vec<f64>) {
            let mut x = Vec::new();
            let mut p = Vec::new();
            for i in 0..100 {
                p.extend([i as f64, i as f64 + 0.5]);
                x.extend([15.0 - 0.01 * i as f64, 15.0 - 0.01 * i as f64 + 0.01 * k]);
            }
            (x, p)
        };
        let c = BranchConfig::default();
        let (x, p) = grid(3.0);
        let b = branches(&x, &p, resolution(&x), 0.6, &c);
        assert!(b.marked, "{b:?}");
        assert!(!branches(&x, &p, resolution(&x), 0.1, &c).marked);
        // Far apart, they need no irregularity.
        let (x, p) = grid(7.0);
        assert!(branches(&x, &p, resolution(&x), 0.1, &c).marked);
    }

    #[test]
    fn branches_find_a_partial_merge() {
        // A clean cast below 100 dbar, two passes above it.
        let (mut x, mut p) = merged(50, 0.08);
        let (x2, p2) = smooth(200, 51.0, 0.0);
        x.extend(x2);
        p.extend(p2);
        let x = stored(x);
        assert!(branches(&x, &p, resolution(&x), 1.0, &BranchConfig::default()).marked);
    }

    #[test]
    fn spacing_counts_distinct_pressures() {
        let p = [1.0, 1.0, 2.0, 3.0, 3.0, 4.0, f64::NAN];
        let s = spacing(&p);
        assert_eq!((s.n_distinct, s.span, s.density), (4, 3.0, 1.0));
        assert_eq!(s.irregularity, 0.0);
    }

    /// Three passes on a 0.5 dbar grid, each at its own random phase, the
    /// pressures stored to 0.1 dbar (as LCLJ's merges).
    fn three_passes(n: usize) -> Vec<f64> {
        let mut s = 99u64;
        let mut u = || {
            s = s.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (s >> 33) as f64 / (1u64 << 31) as f64
        };
        let mut m: Vec<f64> =
            (0..n).flat_map(|i| [0, 1, 2].map(|_| ((i as f64 * 0.5 + 0.5 * u()) * 10.0).round() / 10.0)).collect();
        m.sort_by(|a, b| a.partial_cmp(b).unwrap());
        m
    }

    #[test]
    fn regular_grids_are_regular_and_merges_are_not() {
        let grid: Vec<f64> = (0..200).map(|i| i as f64 * 0.5).collect();
        assert!(gap_irregularity(&grid) < 1e-9);
        // A grid of 0.2 dbar above 20 dbar and 1 dbar below: regular in windows.
        let mut two: Vec<f64> = (0..100).map(|i| i as f64 * 0.2).collect();
        two.extend((20..200).map(|i| i as f64));
        assert!(gap_irregularity(&two) < 0.1);
        let mut m = three_passes(200);
        m.dedup();
        assert!(gap_irregularity(&m) > 0.5, "{}", gap_irregularity(&m));
        assert!(gap_irregularity(&[1.0, 2.0]).is_nan());
    }

    #[test]
    fn dense_needs_a_platform_median_and_both_measures() {
        let c = DenseConfig::default();
        let s = spacing(&three_passes(300));
        let (r, marked) = dense(&s, None, &c);
        assert!(r.is_nan() && !marked);
        // About three levels per 0.5 dbar where the platform has two per dbar.
        let (r, marked) = dense(&s, Some(2.0), &c);
        assert!(marked && r > 2.0, "{r} {s:?}");
        // As dense but on a regular grid: a cast binned finer, not a merge.
        let fine: Vec<f64> = (0..900).map(|i| i as f64 / 6.0).collect();
        assert!(!dense(&spacing(&fine), Some(2.0), &c).1);
        // Irregular but no denser than usual.
        assert!(!dense(&s, Some(5.0), &c).1);
    }

    #[test]
    fn short_run_is_not_marked() {
        let (x, p) = merged(4, 0.1);
        let z = zigzag(&x, &p, resolution(&x), &ZigzagConfig::default());
        assert!(!z.marked && z.run_len < 10, "{z:?}");
    }

    #[test]
    fn mixed_profiles_are_errors_with_how_the_file_marks_them() {
        let t = reason_table();
        let why = |dirs| t[pass_issue(true, false, dirs) as usize].clone();
        assert_eq!(why(DIR_NONE), "no_variable");
        assert_eq!(why(DIR_FILL), "fill");
        assert_eq!(why(DIR_U), "unknown");
        assert_eq!(why(DIR_D), "one_mark");
        assert_eq!(why(DIR_A), "one_mark");
        assert_eq!(why(DIR_A | DIR_D), "several_marks");
        assert_eq!(why(DIR_D | DIR_U), "unknown+several_marks");
        assert_eq!(why(DIR_D | DIR_FILL | DIR_NONE), "no_variable+fill+several_marks");
        // Every mixed profile is an error, whatever its marks.
        for dirs in 1..32u8 {
            assert_eq!(severity(true, pass_issue(true, false, dirs)), SEVERITY_ERROR, "{dirs}");
        }
    }

    #[test]
    fn down_and_up_profiles_are_warned_only_when_the_marks_mislead() {
        let t = reason_table();
        let why = |up, dirs| t[pass_issue(false, up, dirs) as usize].clone();
        // Downcasts: only an A mark or several marks.
        for dirs in [DIR_NONE, DIR_FILL, DIR_U, DIR_D] {
            assert_eq!(why(false, dirs), "", "{dirs}");
        }
        assert_eq!(why(false, DIR_A), "against_order");
        assert_eq!(why(false, DIR_D | DIR_U), "several_marks");
        assert_eq!(why(false, DIR_A | DIR_D), "several_marks+against_order");
        // Upcasts: A is right, D is against, no A or D is unmarked.
        assert_eq!(why(true, DIR_A), "");
        assert_eq!(why(true, DIR_D), "against_order");
        assert_eq!(why(true, DIR_NONE), "up_unmarked");
        assert_eq!(why(true, DIR_FILL), "up_unmarked");
        assert_eq!(why(true, DIR_U), "up_unmarked");
        assert_eq!(why(true, DIR_A | DIR_D), "several_marks+against_order");
        assert_eq!(severity(false, pass_issue(false, true, DIR_U)), SEVERITY_WARNING);
        assert_eq!(severity(false, 0), "");
    }

    #[test]
    fn issue_slots_count_by_severity_and_reason() {
        assert!(issue_slots(false, 0).is_empty());
        let names = |s: Vec<usize>| s.into_iter().map(|i| ISSUE_COUNTS[i]).collect::<Vec<_>>();
        assert_eq!(names(issue_slots(true, R_UNKNOWN | R_SEVERAL_MARKS)), ["n_error", "n_error_unknown", "n_error_several_marks"]);
        assert_eq!(
            names(issue_slots(false, R_SEVERAL_MARKS | R_AGAINST_ORDER)),
            ["n_warning", "n_warning_several_marks", "n_warning_against_order"]
        );
        assert_eq!(names(issue_slots(false, R_UP_UNMARKED)), ["n_warning", "n_warning_up_unmarked"]);
    }

    #[test]
    fn dir_bit_tells_no_variable_from_fill() {
        assert_eq!(dir_bit(None), DIR_NONE);
        assert_eq!(dir_bit(Some("")), DIR_FILL);
        assert_eq!(dir_bit(Some("A")), DIR_A);
        assert_eq!(dir_bit(Some("D")), DIR_D);
        assert_eq!(dir_bit(Some("U")), DIR_U);
    }
}
