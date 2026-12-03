//! Mark duplicate profiles and write a report of them.
//!
//! The groups are those of [`crate::dupgroups`]: profiles linked by `copy` (an
//! copy of a record in the same file, with the same values), `record` (the same cast stored
//! again in one file, otherwise), `key` (the same date and rounded position) or
//! `values` (the same data under a key of its own). Five columns are appended,
//! constant within a profile:
//!
//! - `is_dup`: the profile is in a group (every member, the kept one too);
//! - `dup_group`: the group's id, null outside one;
//! - `dup_reason`: how it is linked, `copy`, `record`, `key`, `values` joined
//!   by `+`;
//! - `dup_keep`: the profile that stands for its group (`true` outside one);
//! - `dup_drop`: `dedup` drops it (a duplicate by `key`, or a later `copy`).
//!
//! Two more mark levels, not profiles, and nothing is dropped by them:
//!
//! - `obs_dup`: the level repeats the pressure of an earlier level of its
//!   profile (in row order): `copy` with the same temperature and salinity
//!   (missing counts as equal to missing), `pres` with other values, `""`
//!   otherwise;
//! - `obs_dup_of`: the `observation_no` of that earlier level (the first with
//!   the pressure), null otherwise.

use std::collections::HashMap;
use std::error::Error;
use std::io::Write;
use std::path::Path;

use polars::prelude::*;

use crate::convert::common;
use crate::dupgroups::{self, Analysis, ValuesOpts, COL_DUP_DROP, COL_DUP_GROUP, COL_DUP_KEEP, COL_DUP_REASON, COL_IS_DUP};
use crate::dupkey::KeyOpts;

/// Level mark: the level repeats an earlier level's pressure (`copy`, `pres` or `""`).
pub const COL_OBS_DUP: &str = "obs_dup";
/// Level mark: the `observation_no` of the earlier level it repeats.
pub const COL_OBS_DUP_OF: &str = "obs_dup_of";

/// Levels marked by `obs_dup`: with the same values (`copy`) and with other values (`pres`).
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct LevelDups {
    pub copy: usize,
    pub pres: usize,
    /// Profiles with at least one marked level.
    pub profiles: usize,
}

/// The first level of each pressure in the current profile, carried across chunks.
#[derive(Default)]
struct LevelMarker {
    profile: Option<(String, u32)>,
    seen: HashMap<u32, (Option<u32>, f32, f32)>,
    marked: bool,
    counts: LevelDups,
}

impl LevelMarker {
    fn mark(&mut self, code: &str, no: u32, obs: Option<u32>, pres: Option<f32>, temp: Option<f32>, psal: Option<f32>) -> (&'static str, Option<u32>) {
        if self.profile.as_ref().is_none_or(|(c, n)| c != code || *n != no) {
            self.profile = Some((code.to_string(), no));
            self.seen.clear();
            self.marked = false;
        }
        let Some(p) = pres.filter(|p| !p.is_nan()) else { return ("", None) };
        let (t, s) = (temp.unwrap_or(f32::NAN), psal.unwrap_or(f32::NAN));
        // +0.0 and -0.0 are one pressure.
        let key = (p + 0.0).to_bits();
        let Some(&(first, t0, s0)) = self.seen.get(&key) else {
            self.seen.insert(key, (obs, t, s));
            return ("", None);
        };
        let same = |x: f32, y: f32| x == y || (x.is_nan() && y.is_nan());
        if !self.marked {
            self.marked = true;
            self.counts.profiles += 1;
        }
        if same(t, t0) && same(s, s0) {
            self.counts.copy += 1;
            ("copy", first)
        } else {
            self.counts.pres += 1;
            ("pres", first)
        }
    }
}

/// Mark the duplicate groups of `src` (see [`crate::dupgroups`]) into `dest`,
/// list the profiles in them in `dups`, and with `pairs` the compared pairs.
pub fn run(
    opts: &KeyOpts,
    values: &ValuesOpts,
    src: &Path,
    dest: &Path,
    dups: &Path,
    pairs: Option<&Path>,
) -> Result<(Analysis, LevelDups), Box<dyn Error>> {
    let a = dupgroups::analyse(src, opts, values)?;
    write_report(dups, &a)?;
    if let Some(p) = pairs {
        dupgroups::write_pairs(p, &a)?;
    }

    let scan = || {
        LazyFrame::scan_parquet(src, common::seq_scan_args())
            .map_err(|e| format!("Cannot scan {}: {}", src.display(), e))
    };
    let base = scan()?.slice(0, 0).collect()?;
    if let Some(c) = [COL_IS_DUP, COL_DUP_GROUP, COL_DUP_REASON, COL_DUP_KEEP, COL_DUP_DROP, COL_OBS_DUP, COL_OBS_DUP_OF].iter().find(|c| base.schema().contains(c)) {
        return Err(format!("{} already has the `{}` column: it was marked before", src.display(), c).into());
    }
    let total = scan()?.select([len().alias("n")]).collect()?.column("n")?.u32()?.get(0).unwrap_or(0) as usize;
    #[allow(clippy::type_complexity)]
    let columns = |(flags, group, reason, keep, drop, odup, odup_of): (Vec<bool>, Vec<Option<u32>>, Vec<String>, Vec<bool>, Vec<bool>, Vec<&str>, Vec<Option<u32>>)| {
        [
            Series::new(COL_IS_DUP.into(), flags),
            Series::new(COL_DUP_GROUP.into(), group),
            Series::new(COL_DUP_REASON.into(), reason),
            Series::new(COL_DUP_KEEP.into(), keep),
            Series::new(COL_DUP_DROP.into(), drop),
            Series::new(COL_OBS_DUP.into(), odup),
            Series::new(COL_OBS_DUP_OF.into(), odup_of),
        ]
    };
    let empty = base.hstack(&columns(Default::default()))?;
    let schema_in = base.schema();
    let level = |name: &str, dtype: DataType| {
        if schema_in.contains(name) {
            col(name).cast(dtype)
        } else {
            lit(NULL).cast(dtype).alias(name)
        }
    };
    let mut marker = LevelMarker::default();
    let schema = empty.schema();
    let out = std::fs::File::create(dest)?;
    let mut writer = ParquetWriter::new(out).set_parallel(false).batched(&schema)?;

    let step = common::chunk_rows();
    let mut wrote_any = false;
    let mut offset = 0usize;
    while offset < total {
        let count = step.min(total - offset);
        let mut df = scan()?.slice(offset as i64, count as IdxSize).collect()?;
        let lv = df
            .clone()
            .lazy()
            .select([
                level("observation_no", DataType::UInt32),
                level("pres", DataType::Float32),
                level("temp", DataType::Float32),
                level("psal", DataType::Float32),
            ])
            .collect()?;
        let (obs, pres, temp, psal) =
            (lv.column("observation_no")?.u32()?, lv.column("pres")?.f32()?, lv.column("temp")?.f32()?, lv.column("psal")?.f32()?);
        let (mut flags, mut group, mut reason, mut keep, mut drop, mut odup, mut odup_of) = (
            Vec::with_capacity(count),
            Vec::with_capacity(count),
            Vec::with_capacity(count),
            Vec::with_capacity(count),
            Vec::with_capacity(count),
            Vec::with_capacity(count),
            Vec::with_capacity(count),
        );
        {
            let pc = df.column("platform_code")?.str()?;
            let pn = df.column("profile_no")?.u32()?;
            let mut last: Option<(&str, u32, usize)> = None;
            for i in 0..df.height() {
                let (code, no) = (pc.get(i).unwrap_or(""), pn.get(i).unwrap_or(0));
                let j = match last {
                    Some((c, n, j)) if c == code && n == no => j,
                    _ => a.index[&(code.to_string(), no)],
                };
                last = Some((code, no, j));
                let p = &a.profs[j];
                flags.push(p.group.is_some());
                group.push(p.group);
                reason.push(dupgroups::reason_str(p.reasons));
                keep.push(p.keep);
                drop.push(p.drop);
                let (m, of) = marker.mark(code, no, obs.get(i), pres.get(i), temp.get(i), psal.get(i));
                odup.push(m);
                odup_of.push(of);
            }
        }
        for s in columns((flags, group, reason, keep, drop, odup, odup_of)) {
            df.with_column(s)?;
        }
        if df.height() > 0 {
            // A slice spanning multiple input row groups collects into columns with
            // several chunks, while the freshly built columns have a single chunk.
            // `write_batch` emits one Arrow record batch per chunk and requires all
            // columns to share chunk boundaries, so align them first.
            df.align_chunks();
            writer.write_batch(&df)?;
            wrote_any = true;
        }
        offset += count;
    }
    if !wrote_any {
        writer.write_batch(&empty)?;
    }
    writer.finish()?;
    crate::meta::stamp(dest, &values.stamp(opts.step("markdup")), &[src])?;
    Ok((a, marker.counts))
}

/// Write the duplicates TSV: one row per profile in a duplicate group, grouped
/// by `dup_group`.
fn write_report(path: &Path, a: &Analysis) -> Result<(), Box<dyn Error>> {
    let mut rows: Vec<usize> = (0..a.profs.len()).filter(|&i| a.profs[i].group.is_some()).collect();
    rows.sort_by_key(|&i| (a.profs[i].group, a.profs[i].id.clone()));
    let mut f = std::io::BufWriter::new(std::fs::File::create(path)?);
    writeln!(
        f,
        "dup_group\tplatform_code\tprofile_no\tprofile_time\tprofile_timestamp\tlongitude\tlatitude\tn_obs\t\
         filename\tn_bad\tdup_reason\tdup_keep\tdup_drop"
    )?;
    for i in rows {
        let p = &a.profs[i];
        writeln!(
            f,
            "{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}",
            p.group.unwrap_or(0),
            p.id.0,
            p.id.1,
            p.profile_time,
            crate::upcast::fmt_ts(p.ts_ms),
            p.lon,
            p.lat,
            p.n_obs,
            p.filename,
            p.n_bad,
            dupgroups::reason_str(p.reasons),
            p.keep,
            p.drop,
        )?;
    }
    f.flush()?;
    Ok(())
}
