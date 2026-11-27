//! `concat convert --upcast`: keep the downcast of full down-and-up casts.
//!
//! Synthetic per-file Parquet, one case per shape: a cast split over records, a
//! full cast in one record, heave steps, one stray level, a record stored bottom
//! up, and a group with up records only.

mod upcast_fixtures;

use std::path::PathBuf;

use ctddump::handle_dispatch;

use polars::prelude::*;
use upcast_fixtures::*;

#[test]
fn test_upcast_drop_default() {
    let (dir, src) = fixtures();
    let out = dir.path().join("out.parquet");
    let report = dir.path().join("report/upcast/test");
    run_concat(&src, &out, &["--threads", "1", "--upcast-report", report.to_str().unwrap()]);
    let df = read(&out);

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

    // observation_no is contiguous 1..N for the trimmed profiles.
    let full = df
        .clone()
        .lazy()
        .filter(col("platform_code").eq(lit("FULL")))
        .collect()
        .unwrap();
    let obs: Vec<u32> = full.column("observation_no").unwrap().u32().unwrap().into_no_null_iter().collect();
    assert_eq!(obs, (1..=300).collect::<Vec<u32>>());

    // Reports.
    let summary = read_tsv(&PathBuf::from(format!("{}.summary.tsv", report.display())));
    let s: std::collections::HashMap<&str, &str> =
        summary[0].iter().map(String::as_str).zip(summary[1].iter().map(String::as_str)).collect();
    assert_eq!(s["upcast"], "drop");
    assert_eq!(s["min_upcast_levels"], "5");
    assert_eq!(s["min_upcast_rise"], "0.5");
    assert_eq!(s["n_one_record"], "1");
    assert_eq!(s["n_split_records"], "2");
    assert_eq!(s["n_up_only"], "2"); // BTUP and UPON
    assert_eq!(s["n_records_dropped"], "2");
    assert_eq!(s["n_levels_dropped"], (847 + 120 + 147).to_string());
    assert_eq!(s["n_platforms"], "4");

    let profiles = read_tsv(&PathBuf::from(format!("{}.profiles.tsv", report.display())));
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

    let platforms = read_tsv(&PathBuf::from(format!("{}.platforms.tsv", report.display())));
    assert_eq!(platforms.len(), 1 + 4);
    assert_eq!(platforms[0][0], "platform_code");
}

#[test]
fn test_upcast_keep_reproduces_interleaved_sort() {
    let (dir, src) = fixtures();
    let out = dir.path().join("out.parquet");
    run_concat(&src, &out, &["--threads", "1", "--upcast", "keep"]);
    let df = read(&out);
    let (p, t) = profile(&df, "SPLT", T0);
    assert_eq!(p.len(), 396 + 847);
    assert!(is_sorted(&p));
    assert!(t.iter().any(|&v| v >= 5_049_000.0));
    let (p, _) = profile(&df, "FULL", T0);
    assert_eq!(p.len(), 447);
}

#[test]
fn test_upcast_no_renumber_drops_too() {
    let (dir, src) = fixtures();
    let out = dir.path().join("out.parquet");
    run_concat(&src, &out, &["--no-renumber"]);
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
    run_concat(&src, &out, &["--threads", "1", "--min-upcast-rise", "0.99"]);
    let (p, _) = profile(&read(&out), "FULL", T0);
    assert_eq!(p.len(), 447);
    // Too many levels required for the 147-level upcast.
    run_concat(&src, &out, &["--threads", "1", "--min-upcast-levels", "200"]);
    let (p, _) = profile(&read(&out), "FULL", T0);
    assert_eq!(p.len(), 447);
}

#[test]
fn test_upcast_rejects_bad_rise() {
    let (dir, src) = fixtures();
    let out = dir.path().join("out.parquet");
    let args: Vec<String> = ["concat", "convert", "--min-upcast-rise", "1.5", src.to_str().unwrap(), out.to_str().unwrap()]
        .iter()
        .map(|s| s.to_string())
        .collect();
    assert!(handle_dispatch(&args).is_err());
}
