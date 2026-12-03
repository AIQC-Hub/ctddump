//! Mark duplicate profiles and write a report of them.
//!
//! The groups are those of [`crate::dupgroups`]: profiles linked by `record`
//! (the same cast stored again in one file), `key` (the same date and rounded
//! position) or `values` (the same data under a key of its own). Four columns
//! are appended, constant within a profile:
//!
//! - `is_dup`: the profile is in a group (every member, the kept one too);
//! - `dup_group`: the group's id, null outside one;
//! - `dup_reason`: how it is linked, `record`, `key`, `values` joined by `+`;
//! - `dup_keep`: `dedup` keeps it (the kept member of its group, or no group).

use std::error::Error;
use std::io::Write;
use std::path::Path;

use polars::prelude::*;

use crate::convert::common;
use crate::dupgroups::{self, Analysis, ValuesOpts, COL_DUP_GROUP, COL_DUP_KEEP, COL_DUP_REASON, COL_IS_DUP};
use crate::dupkey::KeyOpts;

/// Mark the duplicate groups of `src` (see [`crate::dupgroups`]) into `dest`,
/// list the profiles in them in `dups`, and with `pairs` the compared pairs.
pub fn run(
    opts: &KeyOpts,
    values: &ValuesOpts,
    src: &Path,
    dest: &Path,
    dups: &Path,
    pairs: Option<&Path>,
) -> Result<Analysis, Box<dyn Error>> {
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
    if let Some(c) = [COL_IS_DUP, COL_DUP_GROUP, COL_DUP_REASON, COL_DUP_KEEP].iter().find(|c| base.schema().contains(c)) {
        return Err(format!("{} already has the `{}` column: it was marked before", src.display(), c).into());
    }
    let total = scan()?.select([len().alias("n")]).collect()?.column("n")?.u32()?.get(0).unwrap_or(0) as usize;
    let columns = |flags: Vec<bool>, group: Vec<Option<u32>>, reason: Vec<String>, keep: Vec<bool>| {
        [
            Series::new(COL_IS_DUP.into(), flags),
            Series::new(COL_DUP_GROUP.into(), group),
            Series::new(COL_DUP_REASON.into(), reason),
            Series::new(COL_DUP_KEEP.into(), keep),
        ]
    };
    let empty = base.hstack(&columns(vec![], vec![], vec![], vec![]))?;
    let schema = empty.schema();
    let out = std::fs::File::create(dest)?;
    let mut writer = ParquetWriter::new(out).set_parallel(false).batched(&schema)?;

    let step = common::chunk_rows();
    let mut wrote_any = false;
    let mut offset = 0usize;
    while offset < total {
        let count = step.min(total - offset);
        let mut df = scan()?.slice(offset as i64, count as IdxSize).collect()?;
        let (mut flags, mut group, mut reason, mut keep) = (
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
            }
        }
        for s in columns(flags, group, reason, keep) {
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
    Ok(a)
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
         filename\tn_bad\tdup_reason\tdup_keep"
    )?;
    for i in rows {
        let p = &a.profs[i];
        writeln!(
            f,
            "{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}",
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
        )?;
    }
    f.flush()?;
    Ok(())
}
