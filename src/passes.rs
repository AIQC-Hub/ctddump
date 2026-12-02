//! The three tests that tell a profile holding two or more passes of a cast
//! (`mixed`) from a downcast or an upcast, and the profile-level mark that
//! `markpass` writes ([`COL_CAST_PASS`], [`COL_MIXED_BY`]).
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
/// `stored`, `repeat`, `zigzag`; `""` otherwise. Written by `markpass`.
pub const COL_MIXED_BY: &str = "mixed_by";

/// Values of [`COL_CAST_PASS`].
pub const PASS_DOWN: &str = "down";
pub const PASS_UP: &str = "up";
pub const PASS_MIXED: &str = "mixed";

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
#[derive(Debug, Clone, Copy, PartialEq)]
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
#[derive(Debug, Clone, Copy, PartialEq)]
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

    #[test]
    fn short_run_is_not_marked() {
        let (x, p) = merged(4, 0.1);
        let z = zigzag(&x, &p, resolution(&x), &ZigzagConfig::default());
        assert!(!z.marked && z.run_len < 10, "{z:?}");
    }
}
