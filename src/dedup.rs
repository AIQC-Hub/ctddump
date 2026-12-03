//! Remove duplicate profiles, keeping one per duplicate group.
//!
//! On `markdup`'s output (with `dup_keep`) the profiles it marked to keep are
//! kept. Otherwise the groups are built here the same way
//! ([`crate::dupgroups::analyse`], with the same options), so `dedup` also runs
//! standalone. In each group the profile kept has the most levels, then the
//! fewest levels with a bad flag, then comes first in the file; profiles in no
//! group (also those with no key: null timestamp or NaN position) are kept.
//! The rows are streamed in `chunk_rows()` slices. If an `is_dup` column is
//! present it is reset to `false` (the survivors are unique); `dup_group`,
//! `dup_reason` and `dup_keep` stay as `markdup` wrote them, so a kept profile
//! still says that it had duplicates.

use std::error::Error;
use std::path::Path;

use polars::prelude::*;

use crate::convert::common;
use crate::dupgroups::{self, ValuesOpts, COL_DUP_KEEP, COL_IS_DUP};
use crate::dupkey::KeyOpts;

pub fn run(opts: &KeyOpts, values: &ValuesOpts, src: &Path, dest: &Path) -> Result<(), Box<dyn Error>> {
    let scan = || {
        LazyFrame::scan_parquet(src, common::seq_scan_args())
            .map_err(|e| format!("Cannot scan {}: {}", src.display(), e))
    };
    let empty = scan()?.slice(0, 0).collect()?;
    let schema = empty.schema();
    // markdup's decision when it is there; otherwise the same analysis here.
    let analysis = if schema.contains(COL_DUP_KEEP) { None } else { Some(dupgroups::analyse(src, opts, values)?) };
    let has_dup = schema.contains(COL_IS_DUP);
    let total = scan()?.select([len().alias("n")]).collect()?.column("n")?.u32()?.get(0).unwrap_or(0) as usize;

    let out = std::fs::File::create(dest)?;
    let mut writer = ParquetWriter::new(out).set_parallel(false).batched(&schema)?;
    let step = common::chunk_rows();
    let mut wrote_any = false;
    let mut offset = 0usize;
    while offset < total {
        let count = step.min(total - offset);
        let df = scan()?.slice(offset as i64, count as IdxSize).collect()?;
        let mask: BooleanChunked = match &analysis {
            None => df.column(COL_DUP_KEEP)?.bool()?.into_iter().map(|v| Some(v.unwrap_or(true))).collect(),
            Some(a) => {
                let pc = df.column("platform_code")?.str()?;
                let pn = df.column("profile_no")?.u32()?;
                (0..df.height())
                    .map(|i| Some(a.keeps(&(pc.get(i).unwrap_or("").to_string(), pn.get(i).unwrap_or(0)))))
                    .collect()
            }
        };
        let mut kept = df.filter(&mask)?;
        if has_dup && kept.height() > 0 {
            kept.with_column(Series::new(COL_IS_DUP.into(), vec![false; kept.height()]))?;
        }
        if kept.height() > 0 {
            writer.write_batch(&kept)?;
            wrote_any = true;
        }
        offset += count;
    }
    if !wrote_any {
        writer.write_batch(&empty)?;
    }
    writer.finish()?;
    let step = values.stamp(opts.step("dedup")).with("from_dup_keep", analysis.is_none());
    crate::meta::stamp(dest, &step, &[src])?;

    Ok(())
}
