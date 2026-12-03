//! Remove duplicate profiles: the obvious ones only (0.43.1 on).
//!
//! On `markdup`'s output the profiles it marked `dup_drop` are removed (a
//! duplicate by `key`, as in ctddump 0.42, or a `copy` with the same values); profiles
//! linked by `record` or `values` stay, both of them. A file marked by 0.43.0
//! (with `dup_keep` but no `dup_drop`) keeps only its `dup_keep` profiles, as
//! 0.43.0 did. Otherwise the groups are built here the same way
//! ([`crate::dupgroups::analyse`], with the same options), so `dedup` also runs
//! standalone. The rows are streamed in `chunk_rows()` slices. If an `is_dup`
//! column is present it is set again: `true` where the profile still has a
//! linked profile in the output. `dup_group`, `dup_reason`, `dup_keep` and
//! `dup_drop` stay as `markdup` wrote them, so a kept profile still says that
//! it had duplicates.

use std::collections::{HashMap, HashSet};
use std::error::Error;
use std::path::Path;

use polars::prelude::*;

use crate::convert::common;
use crate::dupgroups::{self, ValuesOpts, COL_DUP_DROP, COL_DUP_GROUP, COL_DUP_KEEP, COL_IS_DUP};
use crate::dupkey::KeyOpts;

/// Where the decision comes from.
enum Source {
    /// `markdup` 0.43.1 on: `dup_drop`, and per group the profiles kept.
    Drop(HashMap<u32, u32>),
    /// `markdup` 0.43.0: `dup_keep`, one profile per group.
    Keep,
    /// No marks: the analysis here.
    Analysis(dupgroups::Analysis, HashMap<u32, u32>),
}

/// Per group, the profiles not marked `dup_drop`.
fn survivors(scan: &dyn Fn() -> Result<LazyFrame, Box<dyn Error>>, total: usize) -> Result<HashMap<u32, u32>, Box<dyn Error>> {
    let mut seen: HashSet<(u32, String, u32)> = HashSet::new();
    let step = common::chunk_rows();
    let mut offset = 0usize;
    while offset < total {
        let count = step.min(total - offset);
        let df = scan()?
            .slice(offset as i64, count as IdxSize)
            .select([col("platform_code"), col("profile_no"), col(COL_DUP_GROUP), col(COL_DUP_DROP)])
            .collect()?;
        let (pc, pn) = (df.column("platform_code")?.str()?, df.column("profile_no")?.u32()?);
        let (g, d) = (df.column(COL_DUP_GROUP)?.u32()?, df.column(COL_DUP_DROP)?.bool()?);
        for i in 0..df.height() {
            if let (Some(g), Some(false)) = (g.get(i), d.get(i)) {
                seen.insert((g, pc.get(i).unwrap_or("").to_string(), pn.get(i).unwrap_or(0)));
            }
        }
        offset += count;
    }
    let mut m = HashMap::new();
    for (g, _, _) in seen {
        *m.entry(g).or_insert(0) += 1;
    }
    Ok(m)
}

pub fn run(opts: &KeyOpts, values: &ValuesOpts, src: &Path, dest: &Path) -> Result<(), Box<dyn Error>> {
    let scan = || -> Result<LazyFrame, Box<dyn Error>> {
        Ok(LazyFrame::scan_parquet(src, common::seq_scan_args())
            .map_err(|e| format!("Cannot scan {}: {}", src.display(), e))?)
    };
    let empty = scan()?.slice(0, 0).collect()?;
    let schema = empty.schema();
    let has_dup = schema.contains(COL_IS_DUP);
    let total = scan()?.select([len().alias("n")]).collect()?.column("n")?.u32()?.get(0).unwrap_or(0) as usize;
    // markdup's decision when it is there; otherwise the same analysis here.
    let source = if schema.contains(COL_DUP_DROP) && schema.contains(COL_DUP_GROUP) {
        Source::Drop(survivors(&scan, total)?)
    } else if schema.contains(COL_DUP_KEEP) {
        Source::Keep
    } else {
        let a = dupgroups::analyse(src, opts, values)?;
        let s = a.survivors();
        Source::Analysis(a, s)
    };

    let out = std::fs::File::create(dest)?;
    let mut writer = ParquetWriter::new(out).set_parallel(false).batched(&schema)?;
    let step = common::chunk_rows();
    let mut wrote_any = false;
    let mut offset = 0usize;
    while offset < total {
        let count = step.min(total - offset);
        let df = scan()?.slice(offset as i64, count as IdxSize).collect()?;
        // Per row: kept, and (when kept) still linked to another kept profile.
        let (mask, linked): (BooleanChunked, Vec<bool>) = match &source {
            Source::Drop(surv) => {
                let d = df.column(COL_DUP_DROP)?.bool()?;
                let g = df.column(COL_DUP_GROUP)?.u32()?;
                let mask = d.into_iter().map(|v| Some(!v.unwrap_or(false))).collect();
                let linked = (0..df.height())
                    .filter(|&i| !d.get(i).unwrap_or(false))
                    .map(|i| g.get(i).is_some_and(|g| surv.get(&g).copied().unwrap_or(0) > 1))
                    .collect();
                (mask, linked)
            }
            Source::Keep => {
                let mask: BooleanChunked = df.column(COL_DUP_KEEP)?.bool()?.into_iter().map(|v| Some(v.unwrap_or(true))).collect();
                let n = mask.sum().unwrap_or(0) as usize;
                (mask, vec![false; n])
            }
            Source::Analysis(a, surv) => {
                let pc = df.column("platform_code")?.str()?;
                let pn = df.column("profile_no")?.u32()?;
                let mut mask = Vec::with_capacity(df.height());
                let mut linked = Vec::new();
                for i in 0..df.height() {
                    let id = (pc.get(i).unwrap_or("").to_string(), pn.get(i).unwrap_or(0));
                    let p = a.index.get(&id).map(|&j| &a.profs[j]);
                    let keep = p.is_none_or(|p| !p.drop);
                    mask.push(Some(keep));
                    if keep {
                        linked.push(p.and_then(|p| p.group).is_some_and(|g| surv.get(&g).copied().unwrap_or(0) > 1));
                    }
                }
                (mask.into_iter().collect(), linked)
            }
        };
        let mut kept = df.filter(&mask)?;
        if has_dup && kept.height() > 0 {
            kept.with_column(Series::new(COL_IS_DUP.into(), linked))?;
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
    let step = values.stamp(opts.step("dedup")).with("from_marks", !matches!(source, Source::Analysis(..)));
    crate::meta::stamp(dest, &step, &[src])?;

    Ok(())
}
