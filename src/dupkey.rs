//! Shared duplicate-key logic for `markdup` and `dedup`.
//!
//! Two profiles are considered duplicates when they share the same key, built
//! from `profile_timestamp` (formatted with a strftime string — the date only by
//! default) and `longitude`/`latitude` (rounded to a configurable number of
//! decimals). `platform_code` is deliberately **not** part of the key, so
//! duplicates are detected across platforms. When the file carries `markpass`'s
//! `cast_pass`, whether a profile is `up` is part of the key too.

use std::error::Error;

use polars::prelude::{col, lit, Expr, Schema};

/// A Boolean `_up` column: the profile is marked `up` (`false` without the
/// `cast_pass` column).
pub fn up_expr(schema: &Schema) -> Expr {
    if schema.contains(crate::passes::COL_CAST_PASS) {
        col(crate::passes::COL_CAST_PASS).eq(lit(crate::passes::PASS_UP)).fill_null(false).alias("_up")
    } else {
        lit(false).alias("_up")
    }
}

use chrono::DateTime;

/// How a coordinate is reduced to its rounded integer key component.
#[derive(Copy, Clone, Debug, PartialEq, Eq, clap::ValueEnum)]
pub enum RoundMode {
    /// Round to nearest (ties away from zero)
    Round,
    /// Round toward negative infinity
    Floor,
    /// Round toward positive infinity
    Ceil,
    /// Round toward zero
    Trunc,
}

/// Options controlling how the duplicate key is derived. Defaults: date-only
/// timestamp (`%Y-%m-%d`), 3-decimal rounding, round-to-nearest.
#[derive(Clone, Debug)]
pub struct KeyOpts {
    pub time_format: String,
    pub decimals: u32,
    pub round_mode: RoundMode,
}

impl Default for KeyOpts {
    fn default() -> Self {
        Self { time_format: "%Y-%m-%d".to_string(), decimals: 3, round_mode: RoundMode::Round }
    }
}

/// A profile's duplicate key: (formatted timestamp, rounded longitude, rounded
/// latitude). The coordinates are scaled to integers so keys hash/compare exactly.
pub type DupKey = (String, i64, i64);

impl KeyOpts {
    /// The key settings, for the metadata ([`crate::meta`]).
    pub fn step(&self, name: &str) -> crate::meta::Step {
        crate::meta::Step::new(name)
            .with("time_format", &self.time_format)
            .with("decimals", self.decimals)
            .with("round_mode", format!("{:?}", self.round_mode).to_lowercase())
    }

    /// Validate the strftime format string once, up front, so a bad format is a
    /// clean error rather than a panic when the first timestamp is formatted.
    pub fn validate(&self) -> Result<(), Box<dyn Error>> {
        use chrono::format::{Item, StrftimeItems};
        if StrftimeItems::new(&self.time_format).any(|i| matches!(i, Item::Error)) {
            return Err(format!("invalid --time-format '{}'", self.time_format).into());
        }
        Ok(())
    }

    /// Compute the key for a profile from its timestamp (Unix milliseconds, `None`
    /// if null) and longitude/latitude. Returns `None` when any component is
    /// missing (null timestamp or NaN position) — such a profile is never a
    /// duplicate.
    pub fn key(&self, ts_ms: Option<i64>, lon: f64, lat: f64) -> Option<DupKey> {
        let ts = ts_ms?;
        if lon.is_nan() || lat.is_nan() {
            return None;
        }
        let dt = DateTime::from_timestamp_millis(ts)?;
        let time = dt.naive_utc().format(&self.time_format).to_string();
        Some((time, self.round(lon), self.round(lat)))
    }

    /// [`KeyOpts::key`] for a profile marked `up` or not by `markpass`: an `up`
    /// profile's time part gets a suffix, so a downcast and its own upcast
    /// (same platform, time and position) are never duplicates of each other.
    pub fn key_pass(&self, ts_ms: Option<i64>, lon: f64, lat: f64, up: bool) -> Option<DupKey> {
        let mut k = self.key(ts_ms, lon, lat)?;
        if up {
            k.0.push_str("\u{1}up");
        }
        Some(k)
    }

    /// Scale by `10^decimals`, apply the rounding mode, and return the integer.
    fn round(&self, v: f64) -> i64 {
        let x = v * 10f64.powi(self.decimals as i32);
        let r = match self.round_mode {
            RoundMode::Round => x.round(),
            RoundMode::Floor => x.floor(),
            RoundMode::Ceil => x.ceil(),
            RoundMode::Trunc => x.trunc(),
        };
        r as i64
    }
}
