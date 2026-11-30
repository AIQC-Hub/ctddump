//! `droppres`: drop the upcast levels that `markpres` marked, and count them.
//!
//! The input is a merged (and usually cleaned) Parquet file whose per-file
//! sources went through `markpres`, so every row carries the four mark columns
//! ([`upcast::MARK_COLUMNS`]). The rows with `is_upcast` are dropped, the
//! `observation_no` of every profile that lost rows is renumbered `1..N` in row
//! order, and the four columns are removed, with `src_direction` when present.
//!
//! The reports count the casts from the rows this file still holds, so they
//! describe the data that is kept: after `filter` and `dropqc`, inside the
//! region box. Those steps drop whole profiles, so a cast is either whole or
//! gone. A cast is the group of records sharing `(filename, platform_code,
//! profile_timestamp, longitude, latitude)`; its records are told apart by
//! `src_profile_no` and put back in stored order by `src_observation_no`, so the
//! rise of the upcast is measured as `markpres` measured it.
//!
//! Two streaming passes keep memory bounded: pass 1 reads the mark columns (and,
//! for the report, the rows of the handled casts); pass 2 copies the kept rows.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::error::Error;
use std::path::Path;

use polars::prelude::*;

use crate::convert::common;
use crate::upcast::{self, CastCase, Found, GroupMeta, Outcome, RecInfo, UpcastConfig};

/// What [`run`] did.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Stats {
    pub n_rows: u64,
    pub n_dropped: u64,
    /// Casts counted for the report (0 without `report`).
    pub n_casts: u64,
}

/// One record of a handled cast: its outcome and its rows as
/// `(src_observation_no, pres, is_upcast)`.
struct RecAcc {
    outcome: Outcome,
    rows: Vec<(u32, Option<f32>, bool)>,
}

/// Drop the marked rows of `src` and write the rest to `dest`; with `report`,
/// write `<report>.summary.tsv`, `.profiles.tsv` and `.platforms.tsv`.
pub fn run(src: &Path, dest: &Path, report: Option<&Path>) -> Result<Stats, Box<dyn Error>> {
    let scan = || {
        LazyFrame::scan_parquet(src, common::seq_scan_args())
            .map_err(|e| format!("Cannot scan {}: {}", src.display(), e))
    };
    let empty = scan()?.slice(0, 0).collect()?;
    let schema = empty.schema();
    for c in upcast::MARK_COLUMNS.iter().chain(&["platform_code", "profile_no", "pres"]) {
        if !schema.contains(c) {
            return Err(format!(
                "{} has no `{}` column: run markpres on the per-file Parquet before the merge",
                src.display(),
                c
            )
            .into());
        }
    }
    let opt = |name: &str, dtype: DataType| {
        if schema.contains(name) { col(name).cast(dtype) } else { lit(NULL).cast(dtype).alias(name) }
    };
    let total =
        scan()?.select([len().alias("n")]).collect()?.column("n")?.cast(&DataType::UInt64)?.u64()?.get(0).unwrap_or(0)
            as usize;
    let step = common::chunk_rows();

    // The columns the passes below read, one window at a time.
    let marks_window = |offset: usize, count: usize| -> Result<DataFrame, Box<dyn Error>> {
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
                col(upcast::COL_SRC_PROFILE_NO).cast(DataType::UInt32),
                col(upcast::COL_SRC_OBSERVATION_NO).cast(DataType::UInt32),
                col(upcast::COL_OUTCOME).cast(DataType::String),
                col(upcast::COL_IS_UPCAST).cast(DataType::Boolean),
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

    // Pass 1: the profiles that lose rows, and the handled casts (any record
    // with an outcome other than `sorted`).
    let mut touched: HashSet<(String, u32)> = HashSet::new();
    let mut handled: HashSet<GroupKey> = HashSet::new();
    let mut offset = 0usize;
    while offset < total {
        let count = step.min(total - offset);
        let df = marks_window(offset, count)?;
        let pc = df.column("platform_code")?.str()?;
        let pn = df.column("profile_no")?.u32()?;
        let oc = df.column(upcast::COL_OUTCOME)?.str()?;
        let up = df.column(upcast::COL_IS_UPCAST)?.bool()?;
        for i in 0..df.height() {
            if up.get(i).unwrap_or(false) {
                touched.insert((pc.get(i).unwrap_or("").to_string(), pn.get(i).unwrap_or(0)));
            }
            let o = oc.get(i).unwrap_or("");
            if Outcome::parse(o).is_none() {
                return Err(format!("{}: unknown {} `{}`", src.display(), upcast::COL_OUTCOME, o).into());
            }
            if report.is_some() && o != Outcome::Sorted.as_str() {
                handled.insert(key_at(&df, i)?);
            }
        }
        offset += count;
    }

    // Pass 1b (report): every row of the handled casts, by record.
    let mut groups: Vec<(GroupMeta, BTreeMap<u32, RecAcc>)> = Vec::new();
    let mut index: HashMap<GroupKey, usize> = HashMap::new();
    let mut offset = if handled.is_empty() { total } else { 0 };
    while offset < total {
        let count = step.min(total - offset);
        let df = marks_window(offset, count)?;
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

    // Pass 2: copy the kept rows, renumbering the profiles that lost rows.
    if let Some(dir) = dest.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(dir).map_err(|e| format!("Cannot create {}: {}", dir.display(), e))?;
    }
    // The mark columns, and `src_direction` when markpres (0.39 on) wrote it.
    let mut to_drop: Vec<&str> = upcast::MARK_COLUMNS.to_vec();
    if schema.contains(upcast::COL_SRC_DIRECTION) {
        to_drop.push(upcast::COL_SRC_DIRECTION);
    }
    let out_empty = empty.drop_many(to_drop.iter().copied());
    let out = std::fs::File::create(dest).map_err(|e| format!("Cannot create {}: {}", dest.display(), e))?;
    let mut writer = ParquetWriter::new(out).set_parallel(false).batched(&out_empty.schema())?;
    let renumber = schema.contains("observation_no") && !touched.is_empty();
    let mut next: HashMap<(String, u32), u32> = HashMap::new();
    let mut stats = Stats { n_rows: total as u64, ..Stats::default() };
    let mut wrote_any = false;
    let mut offset = 0usize;
    while offset < total {
        let count = step.min(total - offset);
        let df = scan()?.slice(offset as i64, count as IdxSize).collect()?;
        let up = df.column(upcast::COL_IS_UPCAST)?.bool()?;
        let keep: BooleanChunked = up.into_iter().map(|v| Some(!v.unwrap_or(false))).collect();
        let mut kept = df.filter(&keep)?.drop_many(to_drop.iter().copied());
        stats.n_dropped += (df.height() - kept.height()) as u64;
        if renumber && kept.height() > 0 {
            let pc = kept.column("platform_code")?.cast(&DataType::String)?;
            let pc = pc.str()?;
            let pn = kept.column("profile_no")?.cast(&DataType::UInt32)?;
            let pn = pn.u32()?;
            let old_s = kept.column("observation_no")?.clone();
            let old = old_s.cast(&DataType::UInt32)?;
            let old = old.u32()?;
            let new: UInt32Chunked = (0..kept.height())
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
            kept.with_column(new)?;
        }
        if kept.height() > 0 {
            // A filtered or replaced column can be chunked unlike the others,
            // which the batched writer refuses.
            kept.align_chunks();
            writer.write_batch(&kept)?;
            wrote_any = true;
        }
        offset += count;
    }
    if !wrote_any {
        writer.write_batch(&out_empty)?;
    }
    writer.finish()?;

    if let Some(prefix) = report {
        let found = casts_of(groups);
        stats.n_casts = found.casts.len() as u64;
        let mut found = found;
        upcast::write_reports(prefix, None, &mut found, false)?;
    }
    eprintln!("droppres: {} of {} level(s) dropped.", stats.n_dropped, stats.n_rows);
    Ok(stats)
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
