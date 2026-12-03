//! `report bad-values`: the levels whose source held Sea-Bird's bad value
//! (-9.99e-29) stored as data, from `convert`'s `bad_value` column.
//!
//! One row per platform, variable and input flag (the variable's own `_qc`):
//! the levels and the profiles (`platform_code`, `profile_no`). `set_missing`
//! says whether `convert` set the value missing (temperature and salinity) or
//! only reported it (pressure and depth). Meant for the merged Parquet of a
//! product, where `profile_no` is unique within a platform.

use std::collections::{BTreeMap, HashSet};
use std::error::Error;
use std::io::Write;
use std::path::Path;

use polars::prelude::*;

use crate::convert::common::{self, COL_BAD_VALUE};

const VARIABLES: [(&str, bool); 4] = [("temp", true), ("psal", true), ("pres", false), ("deph", false)];

/// Write the report of `src` to `dest` (stdout when `None`).
pub fn run(src: &Path, dest: Option<&Path>) -> Result<(), Box<dyn Error>> {
    let scan = || {
        LazyFrame::scan_parquet(src, common::seq_scan_args()).map_err(|e| format!("Cannot scan {}: {}", src.display(), e))
    };
    let schema = scan()?.collect_schema()?;
    let mut text = String::from("platform_code\tvariable\tflag\tset_missing\tlevels\tprofiles\n");
    let (mut levels, mut profiles) = (0usize, 0usize);
    if schema.contains(COL_BAD_VALUE) {
        let qc = |v: &str| {
            let name = format!("{v}_qc");
            if schema.contains(&name) {
                col(name.as_str()).cast(DataType::String).fill_null(lit("")).alias(v)
            } else {
                lit("").alias(v)
            }
        };
        let marked = scan()?
            .filter(col(COL_BAD_VALUE).neq(lit("")))
            .select([
                col("platform_code"),
                col("profile_no"),
                col(COL_BAD_VALUE),
                qc("temp"),
                qc("psal"),
                qc("pres"),
                qc("deph"),
            ])
            .collect()?;
        let pc = marked.column("platform_code")?.str()?;
        let pn = marked.column("profile_no")?.cast(&DataType::UInt64)?;
        let pn = pn.u64()?;
        let bv = marked.column(COL_BAD_VALUE)?.str()?;
        // (variable index, platform, flag) -> (levels, profiles)
        let mut rows: BTreeMap<(usize, String, String), (usize, HashSet<u64>)> = BTreeMap::new();
        let mut set: HashSet<(String, u64)> = HashSet::new();
        let flags = VARIABLES.iter().map(|(v, _)| marked.column(v).and_then(|c| c.str().cloned())).collect::<Result<Vec<_>, _>>()?;
        for i in 0..marked.height() {
            let (code, no, mark) = (pc.get(i).unwrap_or(""), pn.get(i).unwrap_or(0), bv.get(i).unwrap_or(""));
            for (k, (var, set_missing)) in VARIABLES.iter().enumerate() {
                if !mark.split('+').any(|m| m == *var) {
                    continue;
                }
                let e = rows.entry((k, code.to_string(), flags[k].get(i).unwrap_or("").to_string())).or_default();
                e.0 += 1;
                e.1.insert(no);
                if *set_missing {
                    levels += 1;
                    set.insert((code.to_string(), no));
                }
            }
        }
        profiles = set.len();
        for ((k, code, flag), (n, p)) in rows {
            let (var, set_missing) = VARIABLES[k];
            text.push_str(&format!("{code}\t{var}\t{flag}\t{set_missing}\t{n}\t{}\n", p.len()));
        }
    }
    match dest {
        Some(p) => {
            if let Some(dir) = p.parent().filter(|d| !d.as_os_str().is_empty()) {
                std::fs::create_dir_all(dir)?;
            }
            std::fs::write(p, &text)?;
        }
        None => std::io::stdout().write_all(text.as_bytes())?,
    }
    eprintln!(
        "{}: {} temperature or salinity values set missing as Sea-Bird's bad value, in {} profiles.",
        src.display(),
        levels,
        profiles
    );
    Ok(())
}
