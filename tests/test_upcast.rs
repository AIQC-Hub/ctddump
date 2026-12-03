//! Full down-and-up casts: `markpres` marks the upcast in the per-file Parquet,
//! `concat convert` carries the marks through its sort, `droppres` drops them.
//!
//! Synthetic per-file Parquet, one case per shape: a cast split over records, a
//! full cast in one record, heave steps, one stray level, a record stored bottom
//! up, and a group with up records only.

mod upcast_fixtures;

use std::path::{Path, PathBuf};

use ctddump::handle_dispatch;

use polars::prelude::*;
use upcast_fixtures::*;

fn with(prefix: &Path, suffix: &str) -> PathBuf {
    PathBuf::from(format!("{}{}", prefix.display(), suffix))
}

const MARKS: [&str; 4] = ["src_profile_no", "src_observation_no", "upcast_outcome", "is_upcast"];

#[test]
fn test_upcast_drop_default() {
    let (dir, src) = fixtures();
    let out = dir.path().join("out.parquet");
    let mark_rep = dir.path().join("report/convert/upcast/test");
    let drop_rep = dir.path().join("report/clean/droppres/test");
    let merged = run_pipeline(
        &src,
        &out,
        &["--threads", "1", "--upcast-report", mark_rep.to_str().unwrap()],
        &["--threads", "1"],
        Some(&drop_rep),
    );

    // The merge keeps every level, sorted, with the marks.
    let m = read(&merged);
    for c in MARKS {
        assert!(m.column(c).is_ok(), "{c} missing from the merge");
    }
    let (p, _) = profile(&m, "SPLT", T0);
    assert_eq!(p.len(), 396 + 847);

    let df = read(&out);
    for c in MARKS {
        let kept = c.starts_with("src_");
        assert_eq!(df.column(c).is_ok(), kept, "{c}: droppres keeps only the source numbers");
    }

    // Split cast: the downcast record alone, 396 levels, 5.5 to 330.9 dbar.
    let (p, t) = profile(&df, "SPLT", T0);
    assert_eq!(p.len(), 396);
    assert!((p[0] - 5.5).abs() < 1e-4 && (p[395] - 330.9).abs() < 1e-3);
    assert!(t.iter().all(|&v| (5_048_001.0..5_049_000.0).contains(&v)));
    assert!(is_sorted(&p));
    let (p, _) = profile(&df, "SPLT", T0 + 3_600_000);
    assert_eq!(p.len(), 100);

    // Full cast in one record: levels up to and including the deepest.
    let (p, t) = profile(&df, "FULL", T0);
    assert_eq!(p.len(), 300);
    assert!((p[299] - 277.36).abs() < 1e-3);
    assert!(is_sorted(&p));
    assert_eq!(t.iter().cloned().fold(0.0, f32::max), 3_469_300.0);

    // Heave steps, stray level, bottom up, up only: every level kept and sorted.
    for (pc, n) in [("HEAV", 1001), ("STRY", 61), ("BTUP", 400), ("UPON", 70)] {
        let (p, _) = profile(&df, pc, T0);
        assert_eq!(p.len(), n, "{pc}");
        assert!(is_sorted(&p), "{pc}");
    }

    // observation_no is contiguous 1..N for the profiles that lost levels.
    let obs = |pc: &str| -> Vec<u32> {
        let d = df.clone().lazy().filter(col("platform_code").eq(lit(pc))).collect().unwrap();
        d.column("observation_no").unwrap().u32().unwrap().into_no_null_iter().collect()
    };
    assert_eq!(obs("FULL"), (1..=300).collect::<Vec<u32>>());
    assert_eq!(obs("SPLT"), (1..=396).chain(1..=100).collect::<Vec<u32>>());

    // markpres's reports, over whole files, with the settings.
    let summary = read_tsv(&with(&mark_rep, ".summary.tsv"));
    let s: std::collections::HashMap<&str, &str> =
        summary[0].iter().map(String::as_str).zip(summary[1].iter().map(String::as_str)).collect();
    assert_eq!(s["upcast"], "drop");
    assert_eq!(s["min_upcast_levels"], "5");
    assert_eq!(s["min_upcast_rise"], "0.5");
    assert_eq!(s["min_upcast_dbar"], "5");
    assert_eq!(s["n_one_record"], "1");
    assert_eq!(s["n_split_records"], "2");
    assert_eq!(s["n_up_only"], "2"); // BTUP and UPON
    assert_eq!(s["n_records_dropped"], "2");
    assert_eq!(s["n_levels_dropped"], (847 + 120 + 147).to_string());
    assert_eq!(s["n_platforms"], "4");

    let profiles = read_tsv(&with(&mark_rep, ".profiles.tsv"));
    let h = &profiles[0];
    let idx = |name: &str| h.iter().position(|c| c == name).unwrap();
    let splt = profiles.iter().find(|r| r[idx("profile_no")] == "5048,5049").unwrap();
    assert_eq!(splt[idx("case")], "split_records");
    assert_eq!(splt[idx("profile_no_dropped")], "5049");
    assert_eq!(splt[idx("profile_timestamp")], "2015-10-30 08:57:16");
    assert_eq!(splt[idx("n_kept")], "396");
    assert_eq!(splt[idx("n_dropped")], "847");
    assert_eq!(splt[idx("pres_max_kept")], "330.9");
    let full = profiles.iter().find(|r| r[idx("platform_code")] == "FULL").unwrap();
    assert_eq!(full[idx("case")], "one_record");
    assert_eq!(full[idx("n_kept")], "300");
    let upon = profiles.iter().find(|r| r[idx("platform_code")] == "UPON").unwrap();
    assert_eq!(upon[idx("case")], "up_only");
    assert_eq!(upon[idx("profile_no")], "10,11");
    assert_eq!(upon[idx("n_dropped")], "0");
    assert_eq!(profiles.len(), 1 + 5);
    assert_eq!(splt[idx("pres_deepest")], "330.9");
    assert_eq!(splt[idx("rise_dbar")], format!("{:.4}", 330.9f32 as f64 - 4.3f32 as f64));
    assert_eq!(splt[idx("rise_share")], "1.0000");
    assert_eq!(full[idx("rise_dbar")], format!("{:.4}", 277.36f32 as f64 - 9.98f32 as f64));

    // Measures: every record of a group in which some record has levels after
    // its deepest.
    let measures = read_tsv(&with(&mark_rep, ".measures.tsv"));
    let mh = &measures[0];
    let mi = |name: &str| mh.iter().position(|c| c == name).unwrap();
    let get = |pc: &str, pn: &str| {
        measures.iter().find(|r| r[mi("platform_code")] == pc && r[mi("profile_no")] == pn).cloned()
    };
    let row = |pc: &str, pn: &str| {
        let r = get(pc, pn).unwrap_or_else(|| panic!("{pc} {pn} missing"));
        (r[mi("class")].clone(), r[mi("outcome")].clone())
    };
    assert_eq!(row("SPLT", "5048"), ("down".into(), "kept_down".into()));
    assert_eq!(row("SPLT", "5049"), ("up".into(), "dropped".into()));
    assert_eq!(row("FULL", "3469"), ("full".into(), "trimmed".into()));
    assert_eq!(row("HEAV", "4639"), ("down".into(), "sorted".into()));
    assert_eq!(row("STRY", "106"), ("down".into(), "sorted".into()));
    assert_eq!(row("BTUP", "3881"), ("up".into(), "kept_up_only".into()));
    assert_eq!(row("UPON", "11"), ("up".into(), "kept_up_only".into()));
    assert_eq!(row("SHAL", "77"), ("neither".into(), "sorted".into()));
    let full_m = get("FULL", "3469").unwrap();
    assert_eq!(full_m[mi("n_obs")], "447");
    assert_eq!(full_m[mi("deepest_index")], "299");
    assert_eq!(full_m[mi("n_after")], "147");
    assert_eq!(full_m[mi("pres_first")], "2.09");
    assert!((full_m[mi("pres_last")].parse::<f32>().unwrap() - 9.98).abs() < 1e-3);
    let shal = get("SHAL", "77").unwrap();
    assert_eq!(shal[mi("rise_dbar")], "2.5000");
    assert!(shal[mi("rise_share")].starts_with("0.83"), "{shal:?}");
    assert_eq!(measures.len(), 1 + 11); // SPLT x4, FULL, HEAV, STRY, BTUP, UPON x2, SHAL

    // droppres counts the same casts here (nothing was filtered out), from the
    // rows it sees: the same profiles and platforms TSVs, and the counts alone
    // in its summary.
    for suf in [".profiles.tsv", ".platforms.tsv"] {
        let a = std::fs::read_to_string(with(&mark_rep, suf)).unwrap();
        let b = std::fs::read_to_string(with(&drop_rep, suf)).unwrap();
        assert_eq!(a, b, "{suf}");
    }
    let ds = read_tsv(&with(&drop_rep, ".summary.tsv"));
    assert_eq!(ds[0][0], "n_one_record");
    assert_eq!(ds[1], summary[1][4..].to_vec());
    assert!(!with(&drop_rep, ".measures.tsv").exists());
}

#[test]
fn test_droppres_counts_only_the_casts_it_sees() {
    let (dir, src) = fixtures();
    let marked = dir.path().join("marked");
    run_markpres(&src, Some(&marked), &[]);
    // Merge only the split-cast file, as if a filter had dropped the rest.
    let merged = dir.path().join("merged.parquet");
    run_concat(&marked, &merged, &["--threads", "1", "--pattern", "GL_PR_CT_SPLT*"]);
    let out = dir.path().join("out.parquet");
    let rep = dir.path().join("rep");
    run_droppres(&merged, &out, Some(&rep));
    let s = read_tsv(&with(&rep, ".summary.tsv"));
    let get = |n: &str| s[1][s[0].iter().position(|c| c == n).unwrap()].clone();
    assert_eq!(get("n_split_records"), "2");
    assert_eq!(get("n_one_record"), "0");
    assert_eq!(get("n_up_only"), "0");
    assert_eq!(get("n_levels_dropped"), (847 + 120).to_string());
    assert_eq!(read(&out).height(), 396 + 100);
}

#[test]
fn test_unmarked_merge_reproduces_interleaved_sort() {
    // concat convert alone, on unmarked files: the 0.37.2 output.
    let (dir, src) = fixtures();
    let out = dir.path().join("out.parquet");
    run_concat(&src, &out, &["--threads", "1"]);
    let df = read(&out);
    let (p, t) = profile(&df, "SPLT", T0);
    assert_eq!(p.len(), 396 + 847);
    assert!(is_sorted(&p));
    assert!(t.iter().any(|&v| v >= 5_049_000.0));
    let (p, _) = profile(&df, "FULL", T0);
    assert_eq!(p.len(), 447);
    assert!(df.column("is_upcast").is_err());
}

#[test]
fn test_upcast_keep_marks_nothing() {
    let (dir, src) = fixtures();
    let out = dir.path().join("out.parquet");
    let plain = dir.path().join("plain.parquet");
    run_pipeline(&src, &out, &["--upcast", "keep", "--no-split-records"], &["--threads", "1"], None);
    run_concat(&src, &plain, &["--threads", "1"]);
    // The data of 0.37.2, with the profile marks and the source numbers beside it
    // (and without the split of overlapping records, 0.43).
    let df = read(&out);
    assert!(df.column("cast_pass").is_ok() && df.column("mixed_by").is_ok());
    let mut extra = vec!["cast_pass", "mixed_by", "pass_severity", "pass_reason", "src_profile_no", "src_observation_no"];
    extra.extend(ctddump::markpass::FACT_COLUMNS);
    assert!(df.drop_many(extra).equals_missing(&read(&plain)));
}

#[test]
fn test_upcast_no_renumber_drops_too() {
    let (dir, src) = fixtures();
    let out = dir.path().join("out.parquet");
    run_pipeline(&src, &out, &[], &["--no-renumber"], None);
    let df = read(&out);
    let (p, _) = profile(&df, "SPLT", T0);
    assert_eq!(p.len(), 396);
    let (p, _) = profile(&df, "FULL", T0);
    assert_eq!(p.len(), 300);
}

#[test]
fn test_upcast_thresholds() {
    let (dir, src) = fixtures();
    let out = dir.path().join("out.parquet");
    // A rise of 0.99 of the span: the full cast's upcast (277 -> 10 of a 275 span)
    // falls short, so the record is sorted whole.
    run_pipeline(&src, &out, &["--min-upcast-rise", "0.99"], &["--threads", "1"], None);
    let (p, _) = profile(&read(&out), "FULL", T0);
    assert_eq!(p.len(), 447);
    // The shallow heave record: sorted at the 5 dbar floor, a full cast at 2.
    let (p, _) = profile(&read(&out), "SHAL", T0);
    assert_eq!(p.len(), 30);
    run_pipeline(&src, &out, &["--min-upcast-dbar", "2"], &["--threads", "1"], None);
    let (p, _) = profile(&read(&out), "SHAL", T0);
    assert_eq!(p.len(), 20);
    // Too many levels required for the 147-level upcast.
    run_pipeline(&src, &out, &["--min-upcast-levels", "200"], &["--threads", "1"], None);
    let (p, _) = profile(&read(&out), "FULL", T0);
    assert_eq!(p.len(), 447);
}

#[test]
fn test_markpres_keeps_the_source_order() {
    let (dir, src) = fixtures();
    let marked = dir.path().join("marked");
    run_markpres(&src, Some(&marked), &[]);
    let df = read(&marked.join("GL_PR_CT_FULL.parquet"));
    assert_eq!(df.height(), 447);
    let obs: Vec<u32> = df.column("src_observation_no").unwrap().u32().unwrap().into_no_null_iter().collect();
    assert_eq!(obs, (1..=447).collect::<Vec<u32>>());
    let up: Vec<bool> = df.column("is_upcast").unwrap().bool().unwrap().into_no_null_iter().collect();
    assert_eq!(up.iter().filter(|&&u| u).count(), 147);
    assert!(up[300..].iter().all(|&u| u) && up[..300].iter().all(|&u| !u));
    let oc = df.column("upcast_outcome").unwrap().str().unwrap();
    assert!(oc.into_no_null_iter().all(|o| o == "trimmed"));

    // After the merge, the stored order can be rebuilt from the two src columns.
    let merged = dir.path().join("merged.parquet");
    run_concat(&marked, &merged, &["--threads", "1"]);
    let m = read(&merged)
        .lazy()
        .filter(col("platform_code").eq(lit("SPLT")).and(col("src_profile_no").eq(lit(5049u32))))
        .sort(["src_observation_no"], Default::default())
        .collect()
        .unwrap();
    let p: Vec<f32> = m.column("pres").unwrap().f32().unwrap().into_no_null_iter().collect();
    assert_eq!(p.len(), 847);
    assert!(p.windows(2).all(|w| w[0] >= w[1]), "upcast record back in stored order");
}

#[test]
fn test_markpres_refuses_marked_input_and_dest_inside_src() {
    let (dir, src) = fixtures();
    let marked = dir.path().join("marked");
    run_markpres(&src, Some(&marked), &[]);
    let args = |a: &[&Path]| -> Vec<String> {
        let mut v = vec!["markpres".to_string()];
        v.extend(a.iter().map(|p| p.to_str().unwrap().to_string()));
        v
    };
    let err = handle_dispatch(&args(&[&marked, &dir.path().join("again")])).unwrap_err().to_string();
    assert!(err.contains("marked before"), "{err}");
    let err = handle_dispatch(&args(&[&src, &src.join("marked")])).unwrap_err().to_string();
    assert!(err.contains("must not be inside"), "{err}");
    let err = handle_dispatch(&args(&[&src])).unwrap_err().to_string();
    assert!(err.contains("Nothing to write"), "{err}");
}

#[test]
fn test_droppres_refuses_unmarked_input() {
    let (dir, src) = fixtures();
    let merged = dir.path().join("merged.parquet");
    run_concat(&src, &merged, &["--threads", "1"]);
    let args: Vec<String> = ["droppres", merged.to_str().unwrap(), dir.path().join("o.parquet").to_str().unwrap()]
        .iter()
        .map(|s| s.to_string())
        .collect();
    let err = handle_dispatch(&args).unwrap_err().to_string();
    assert!(err.contains("run markpres"), "{err}");
}

#[test]
fn test_upcast_rejects_bad_rise() {
    let (dir, src) = fixtures();
    let args: Vec<String> =
        ["markpres", "--min-upcast-rise", "1.5", src.to_str().unwrap(), dir.path().join("m").to_str().unwrap()]
            .iter()
            .map(|s| s.to_string())
            .collect();
    assert!(handle_dispatch(&args).is_err());
}

/// Write `GL_PR_CT_SALT.parquet`: records of one cast (same time and position),
/// each with its pressures and salinity (`None` = missing); temperature is valid
/// everywhere.
/// One record for [`write_salt`]: `profile_no`, pressures, salinity.
type SaltRec = (u32, Vec<f32>, Vec<Option<f32>>);

fn write_salt(src: &Path, recs: &[SaltRec]) {
    std::fs::create_dir_all(src).unwrap();
    let (mut pn, mut obs, mut pres, mut psal) = (vec![], vec![], vec![], vec![]);
    for (no, p, s) in recs {
        assert_eq!(p.len(), s.len());
        for i in 0..p.len() {
            pn.push(*no);
            obs.push(i as u32 + 1);
            pres.push(p[i]);
            psal.push(s[i]);
        }
    }
    let n = pres.len();
    let ts = Series::new("profile_timestamp".into(), vec![T0; n])
        .cast(&DataType::Datetime(TimeUnit::Milliseconds, None))
        .unwrap();
    let mut df = DataFrame::new(vec![
        Series::new("platform_code".into(), vec!["SALT"; n]),
        Series::new("profile_no".into(), pn),
        ts,
        Series::new("observation_no".into(), obs),
        Series::new("longitude".into(), vec![7.3f32; n]),
        Series::new("latitude".into(), vec![43.6f32; n]),
        Series::new("filename".into(), vec!["GL_PR_CT_SALT"; n]),
        Series::new("temp".into(), vec![14.0f32; n]),
        Series::new("psal".into(), psal),
        Series::new("pres".into(), pres),
    ])
    .unwrap();
    ParquetWriter::new(std::fs::File::create(src.join("GL_PR_CT_SALT.parquet")).unwrap()).finish(&mut df).unwrap();
}

/// Salinity valid from level `from` on.
fn psal_from(n: usize, from: usize) -> Vec<Option<f32>> {
    (0..n).map(|i| if i >= from { Some(35.0) } else { None }).collect()
}

/// The case column of the one cast in a profiles TSV.
fn only_case(prefix: &Path) -> String {
    let t = read_tsv(&PathBuf::from(format!("{}.profiles.tsv", prefix.display())));
    assert_eq!(t.len(), 2, "one cast");
    t[1][t[0].iter().position(|h| h == "case").unwrap()].clone()
}

/// A full cast in one record whose salinity is valid only in its upcast is
/// kept whole: dropping the upcast would leave no salinity, and dropna would
/// then drop the whole profile. upcast-recount decides it the same way.
#[test]
fn test_cast_with_salinity_only_in_the_upcast_is_kept_whole() {
    let dir = tempfile::tempdir().unwrap();
    let src = dir.path().join("src");
    let mut pres = ramp(2.0, 200.0, 50);
    pres.extend(ramp(195.0, 5.0, 40));
    write_salt(&src, &[(1, pres.clone(), psal_from(90, 50))]);

    let (mark, drop) = (dir.path().join("rep/mark"), dir.path().join("rep/drop"));
    let out = dir.path().join("out.parquet");
    run_pipeline(&src, &out, &["--upcast-report", mark.to_str().unwrap()], &["--threads", "1"], Some(&drop));
    assert_eq!(read(&out).height(), 90, "nothing dropped");
    assert_eq!(only_case(&mark), "kept_whole");
    assert_eq!(only_case(&drop), "kept_whole");
    let m = read_tsv(&PathBuf::from(format!("{}.measures.tsv", mark.display())));
    let col = |n: &str| m[0].iter().position(|h| h == n).unwrap();
    assert_eq!(m[1][col("outcome")], "kept_whole");
    assert_eq!((m[1][col("n_psal_down")].as_str(), m[1][col("n_psal_up")].as_str()), ("0", "40"));
    assert_eq!((m[1][col("n_temp_down")].as_str(), m[1][col("n_temp_up")].as_str()), ("50", "40"));
    let s = read_tsv(&PathBuf::from(format!("{}.summary.tsv", drop.display())));
    let get = |n: &str| s[1][s[0].iter().position(|h| h == n).unwrap()].clone();
    assert_eq!((get("n_kept_whole"), get("n_one_record"), get("n_levels_dropped")), ("1".into(), "0".into(), "0".into()));

    let na = dir.path().join("na.parquet");
    dispatch(&["dropna", out.to_str().unwrap(), na.to_str().unwrap()]);
    assert_eq!(read(&na).height(), 90, "the profile keeps its salinity and survives dropna");

    let re = dir.path().join("rep/re");
    dispatch(&["upcast-recount", &format!("{}.measures.tsv", mark.display()), re.to_str().unwrap()]);
    for ext in ["summary", "profiles", "platforms", "measures"] {
        let a = std::fs::read_to_string(format!("{}.{ext}.tsv", mark.display())).unwrap();
        let b = std::fs::read_to_string(format!("{}.{ext}.tsv", re.display())).unwrap();
        assert_eq!(a, b, "{ext}");
    }

    // With one valid salinity in the downcast, the upcast is dropped as usual.
    let src2 = dir.path().join("src2");
    write_salt(&src2, &[(1, pres, psal_from(90, 49))]);
    let out2 = dir.path().join("out2.parquet");
    let drop2 = dir.path().join("rep/drop2");
    run_pipeline(&src2, &out2, &[], &["--threads", "1"], Some(&drop2));
    assert_eq!(read(&out2).height(), 50);
    assert_eq!(only_case(&drop2), "one_record");
}

/// The same for a cast split over records: the up record holds the only
/// salinity, so neither record is dropped.
#[test]
fn test_split_cast_with_salinity_only_in_the_up_record_is_kept_whole() {
    let dir = tempfile::tempdir().unwrap();
    let src = dir.path().join("src");
    write_salt(
        &src,
        &[(1, ramp(2.0, 200.0, 50), vec![None; 50]), (2, ramp(198.0, 3.0, 45), vec![Some(35.0); 45])],
    );
    let (mark, drop) = (dir.path().join("rep/mark"), dir.path().join("rep/drop"));
    let out = dir.path().join("out.parquet");
    run_pipeline(&src, &out, &["--upcast-report", mark.to_str().unwrap()], &["--threads", "1"], Some(&drop));
    assert_eq!(read(&out).height(), 95);
    assert_eq!(only_case(&mark), "kept_whole");
    assert_eq!(only_case(&drop), "kept_whole");

    // A second down record with salinity supplies it: the split goes ahead.
    let src2 = dir.path().join("src2");
    write_salt(
        &src2,
        &[
            (1, ramp(2.0, 200.0, 50), vec![None; 50]),
            (2, ramp(198.0, 3.0, 45), vec![Some(35.0); 45]),
            (3, ramp(1.0, 150.0, 30), vec![Some(35.0); 30]),
        ],
    );
    let out2 = dir.path().join("out2.parquet");
    let drop2 = dir.path().join("rep/drop2");
    run_pipeline(&src2, &out2, &[], &["--threads", "1"], Some(&drop2));
    assert_eq!(read(&out2).height(), 80);
    assert_eq!(only_case(&drop2), "split_records");
}

/// `(cast_pass, mixed_by, rows)` of the one profile of `df` (panics on more).
fn one_mark(df: &DataFrame) -> (String, String, usize) {
    let s = |c: &str| {
        let v: Vec<String> =
            df.column(c).unwrap().str().unwrap().into_no_null_iter().map(String::from).collect::<std::collections::BTreeSet<_>>().into_iter().collect();
        assert_eq!(v.len(), 1, "{c}: {v:?}");
        v[0].clone()
    };
    assert_eq!(df.column("profile_no").unwrap().n_unique().unwrap(), 1, "one profile");
    (s("cast_pass"), s("mixed_by"), df.height())
}

/// markpass keeps a separated upcast as its own profile only when both parts
/// keep the variables they have: an upcast without salinity would be dropped
/// by dropna, so the cast stays whole and is marked mixed (`stored`). In drop
/// mode the upcast is dropped as before and the downcast is a plain `down`.
/// A cast 0.38 kept whole (salinity only in the upcast) is `mixed` either way.
#[test]
fn test_markpass_keeps_a_cast_whole_when_a_part_would_lose_a_variable() {
    let dir = tempfile::tempdir().unwrap();
    let mut pres = ramp(2.0, 200.0, 50);
    pres.extend(ramp(195.0, 5.0, 40));
    let run = |name: &str, psal: Vec<Option<f32>>, mode: &str| -> DataFrame {
        let src = dir.path().join(format!("src-{name}"));
        write_salt(&src, &[(1, pres.clone(), psal)]);
        let marked = dir.path().join(format!("marked-{name}"));
        let merged = dir.path().join(format!("merged-{name}.parquet"));
        let out = dir.path().join(format!("out-{name}-{mode}.parquet"));
        if !merged.exists() {
            run_markpres(&src, Some(&marked), &["--threads", "1"]);
            run_concat(&marked, &merged, &["--threads", "1"]);
        }
        dispatch(&["markpass", "--upcast", mode, merged.to_str().unwrap(), out.to_str().unwrap()]);
        read(&out)
    };
    // Salinity only in the downcast.
    let down_only: Vec<Option<f32>> = (0..90).map(|i| if i < 50 { Some(35.0) } else { None }).collect();
    assert_eq!(one_mark(&run("down", down_only.clone(), "keep")), ("mixed".into(), "stored".into(), 90));
    assert_eq!(one_mark(&run("down", down_only, "drop")), ("down".into(), "".into(), 50));
    // Salinity only in the upcast (0.38's kept_whole).
    assert_eq!(one_mark(&run("up", psal_from(90, 50), "keep")), ("mixed".into(), "stored".into(), 90));
    assert_eq!(one_mark(&run("up", psal_from(90, 50), "drop")), ("mixed".into(), "stored".into(), 90));
}
