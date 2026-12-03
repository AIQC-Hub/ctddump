//! 0.43: records of one file, platform, time and position that overlap in
//! pressure (the same cast stored again) are kept apart by `markpres` and
//! `concat`, and are linked in `markdup` (`record`, or `copy` for an exact
//! copy); the same data under another platform code is linked too (`values`).
//! 0.43.1: `dedup` drops only exact copies and the duplicates by date and
//! position (as 0.42); the others stay, linked.

mod upcast_fixtures;

use std::collections::BTreeMap;
use std::path::Path;

use polars::prelude::*;
use upcast_fixtures::{dispatch, read, run_concat, run_markpres};

const T0: i64 = 1_446_195_436_000;
/// A day: the date key keeps casts a day apart from being duplicates.
const DAY: i64 = 86_400_000;

/// One source record: profile_no, time, lon, lat, pres, temp, psal, psal_qc.
struct R {
    no: u32,
    ts: i64,
    lon: f32,
    lat: f32,
    pres: Vec<f32>,
    temp: Vec<f32>,
    psal: Vec<f32>,
    psal_qc: &'static str,
}

fn levels(a: f32, n: usize, step: f32) -> Vec<f32> {
    (0..n).map(|i| a + step * i as f32).collect()
}

/// Water: temperature and salinity as functions of pressure.
fn water(p: &[f32]) -> (Vec<f32>, Vec<f32>) {
    (p.iter().map(|p| 15.0 - p * 0.01).collect(), p.iter().map(|p| 35.0 + p * 0.001).collect())
}

fn r(no: u32, ts: i64, pres: Vec<f32>) -> R {
    let (temp, psal) = water(&pres);
    R { no, ts, lon: 7.30437, lat: 43.63913, pres, temp, psal, psal_qc: "1" }
}

fn write(dir: &Path, stem: &str, platform: &str, recs: &[R]) {
    let (mut pc, mut pn, mut ts, mut obs, mut lon, mut lat, mut fname) = (vec![], vec![], vec![], vec![], vec![], vec![], vec![]);
    let (mut pres, mut temp, mut psal, mut tqc, mut sqc, mut pqc) = (vec![], vec![], vec![], vec![], vec![], vec![]);
    for r in recs {
        for i in 0..r.pres.len() {
            pc.push(platform.to_string());
            pn.push(r.no);
            ts.push(r.ts);
            obs.push(i as u32 + 1);
            lon.push(r.lon);
            lat.push(r.lat);
            fname.push(stem.to_string());
            pres.push(r.pres[i]);
            temp.push(r.temp[i]);
            psal.push(r.psal[i]);
            tqc.push("1");
            sqc.push(r.psal_qc);
            pqc.push("1");
        }
    }
    let n = pc.len();
    let mut df = DataFrame::new(vec![
        Series::new("platform_code".into(), pc),
        Series::new("profile_no".into(), pn),
        Series::new("profile_time".into(), vec![0.0f64; n]),
        Series::new("profile_timestamp".into(), ts).cast(&DataType::Datetime(TimeUnit::Milliseconds, None)).unwrap(),
        Series::new("observation_no".into(), obs),
        Series::new("longitude".into(), lon),
        Series::new("latitude".into(), lat),
        Series::new("filename".into(), fname),
        Series::new("temp".into(), temp),
        Series::new("temp_qc".into(), tqc),
        Series::new("psal".into(), psal),
        Series::new("psal_qc".into(), sqc),
        Series::new("pres".into(), pres),
        Series::new("pres_qc".into(), pqc),
    ])
    .unwrap();
    ParquetWriter::new(std::fs::File::create(dir.join(format!("{stem}.parquet"))).unwrap()).finish(&mut df).unwrap();
}

fn tsv_rows(path: &Path) -> Vec<BTreeMap<String, String>> {
    let text = std::fs::read_to_string(path).unwrap();
    let mut lines = text.lines();
    let head: Vec<String> = lines.next().unwrap().split('\t').map(String::from).collect();
    lines.map(|l| head.iter().cloned().zip(l.split('\t').map(String::from)).collect()).collect()
}

/// Per profile of `platform`: (profile_no, rows, src_profile_nos joined by ",").
fn profiles(df: &DataFrame, platform: &str) -> Vec<(u32, u32, String)> {
    let g = df
        .clone()
        .lazy()
        .filter(col("platform_code").eq(lit(platform)))
        .group_by([col("profile_no")])
        .agg([len().alias("n"), col("src_profile_no").unique().sort(Default::default()).alias("recs")])
        .sort(["profile_no"], Default::default())
        .collect()
        .unwrap();
    let no: Vec<u32> = g.column("profile_no").unwrap().u32().unwrap().into_no_null_iter().collect();
    let n: Vec<u32> = g.column("n").unwrap().u32().unwrap().into_no_null_iter().collect();
    let recs: Vec<String> = g
        .column("recs")
        .unwrap()
        .list()
        .unwrap()
        .into_no_null_iter()
        .map(|s| s.u32().unwrap().into_no_null_iter().map(|v| v.to_string()).collect::<Vec<_>>().join(","))
        .collect();
    no.into_iter().zip(n).zip(recs).map(|((a, b), c)| (a, b, c)).collect()
}

/// A profile's value of a per-profile column (as text).
fn value(df: &DataFrame, platform: &str, no: u32, column: &str) -> String {
    let d = df
        .clone()
        .lazy()
        .filter(col("platform_code").eq(lit(platform)).and(col("profile_no").eq(lit(no))))
        .select([col(column).cast(DataType::String)])
        .collect()
        .unwrap();
    d.column(column).unwrap().str().unwrap().get(0).unwrap_or("null").to_string()
}

/// markpres, concat convert, markpass, markdup; returns the marked file and the
/// work directory.
fn chain(src: &Path, work: &Path, mark: &[&str]) -> std::path::PathBuf {
    let marked = work.join("marked");
    let merged = work.join("merged.parquet");
    let passed = work.join("passed.parquet");
    let mut m = ["--threads", "1", "--upcast-report", work.join("up/t").to_str().unwrap()].iter().map(|s| s.to_string()).collect::<Vec<_>>();
    m.extend(mark.iter().map(|s| s.to_string()));
    let m: Vec<&str> = m.iter().map(String::as_str).collect();
    run_markpres(src, Some(&marked), &m);
    run_concat(&marked, &merged, &["--threads", "1"]);
    dispatch(&["markpass", merged.to_str().unwrap(), passed.to_str().unwrap()]);
    let dup = work.join("dup.parquet");
    dispatch(&[
        "markdup",
        "--pairs",
        work.join("pairs.tsv").to_str().unwrap(),
        passed.to_str().unwrap(),
        dup.to_str().unwrap(),
        work.join("dups.tsv").to_str().unwrap(),
    ]);
    dup
}

#[test]
fn a_cast_stored_again_becomes_a_duplicate_and_a_split_cast_stays_joined() {
    let dir = tempfile::tempdir().unwrap();
    let src = dir.path().join("src");
    std::fs::create_dir_all(&src).unwrap();
    // T0: a top (1) and a bottom (2) record of one cast, plus a copy of the
    // whole cast at 0.5 dbar (3). T0 + 1 day: the same 40 levels stored twice,
    // the first with every salinity flagged 4 (4, 5). T0 + 2 days: an ordinary
    // cast (6).
    let mut flagged = r(4, T0 + DAY, levels(1.0, 40, 1.0));
    flagged.psal_qc = "4";
    write(
        &src,
        "GL_PR_CT_DESI",
        "DESI",
        &[
            r(1, T0, levels(1.0, 30, 1.0)),
            r(2, T0, levels(30.0, 30, 1.0)),
            r(3, T0, levels(1.0, 117, 0.5)),
            flagged,
            r(5, T0 + DAY, levels(1.0, 40, 1.0)),
            r(6, T0 + 2 * DAY, levels(1.0, 50, 1.0)),
        ],
    );
    let work = dir.path().join("work");
    let dup = chain(&src, &work, &[]);
    let df = read(&dup);
    // The first part keeps the profile's number; the parts kept apart are
    // numbered after the platform's other profiles.
    assert_eq!(
        profiles(&df, "DESI"),
        [(1, 60, "1,2".to_string()), (2, 40, "4".to_string()), (3, 50, "6".to_string()), (4, 117, "3".to_string()), (5, 40, "5".to_string())]
    );
    for no in 1..=5 {
        assert_eq!(value(&df, "DESI", no, "cast_pass"), "down", "profile {no}");
    }
    // T0: the copy at another binning is linked (`record`), and both stay; the
    // finer one (more levels) stands for the group.
    assert_eq!(value(&df, "DESI", 1, "dup_reason"), "record");
    assert_eq!(value(&df, "DESI", 1, "dup_keep"), "false");
    assert_eq!(value(&df, "DESI", 4, "dup_keep"), "true");
    assert_eq!(value(&df, "DESI", 1, "dup_drop"), "false");
    assert_eq!(value(&df, "DESI", 4, "dup_drop"), "false");
    // T0 + 1 day: an exact copy (`copy`); the first in the file is kept,
    // whatever its flags.
    assert_eq!(value(&df, "DESI", 2, "dup_reason"), "copy");
    assert_eq!(value(&df, "DESI", 2, "dup_keep"), "true");
    assert_eq!(value(&df, "DESI", 2, "dup_drop"), "false");
    assert_eq!(value(&df, "DESI", 5, "dup_keep"), "false");
    assert_eq!(value(&df, "DESI", 5, "dup_drop"), "true");
    assert_eq!(value(&df, "DESI", 3, "is_dup"), "false");
    assert_eq!(value(&df, "DESI", 3, "dup_group"), "null");
    assert_eq!(value(&df, "DESI", 3, "dup_keep"), "true");
    assert_eq!(value(&df, "DESI", 3, "dup_drop"), "false");
    // The pairs TSV: the 40 levels match, and all their salinity flags differ.
    let pairs = tsv_rows(&work.join("pairs.tsv"));
    let p = pairs.iter().find(|p| p["profile_no_a"] == "2").unwrap();
    assert_eq!((p["reason"].as_str(), p["profile_no_b"].as_str(), p["kept"].as_str(), p["dropped"].as_str()), ("copy", "5", "a", "b"));
    assert_eq!((p["n_matched"].as_str(), p["psal_qc_diff"].as_str(), p["temp_qc_diff"].as_str()), ("40", "40", "0"));
    assert_eq!(p["dt_seconds"], "0");
    let p = pairs.iter().find(|p| p["profile_no_a"] == "1").unwrap();
    assert_eq!((p["reason"].as_str(), p["profile_no_b"].as_str(), p["kept"].as_str(), p["dropped"].as_str()), ("record", "4", "b", ""));
    // markpres's records TSV lists the records of the groups it split.
    let recs = tsv_rows(&work.join("up/t.records.tsv"));
    let parts: Vec<(&str, &str)> = recs.iter().map(|r| (r["profile_no"].as_str(), r["part"].as_str())).collect();
    assert_eq!(parts, [("1", "0"), ("2", "0"), ("3", "1"), ("4", "0"), ("5", "1")]);

    // dedup drops what markdup marked, and on its own drops the same. The two
    // records at T0 stay, still linked (is_dup); the kept exact copy is no
    // longer a duplicate.
    let kept = work.join("kept.parquet");
    dispatch(&["dedup", dup.to_str().unwrap(), kept.to_str().unwrap()]);
    let alone = work.join("alone.parquet");
    dispatch(&["dedup", work.join("passed.parquet").to_str().unwrap(), alone.to_str().unwrap()]);
    let k = read(&kept);
    assert_eq!(profiles(&k, "DESI").iter().map(|p| p.0).collect::<Vec<_>>(), [1, 2, 3, 4]);
    assert_eq!(profiles(&read(&alone), "DESI"), profiles(&k, "DESI"));
    let linked: Vec<String> = (1..=4).map(|no| value(&k, "DESI", no, "is_dup")).collect();
    assert_eq!(linked, ["true", "false", "false", "true"]);

    // ctddump 0.42: every record of a group joined.
    let work2 = dir.path().join("work2");
    let df2 = read(&chain(&src, &work2, &["--no-split-records"]));
    assert_eq!(profiles(&df2, "DESI").iter().map(|p| p.1).collect::<Vec<_>>(), [177, 80, 50]);
}

#[test]
fn a_date_and_position_duplicate_counts_a_record_group_as_one_profile() {
    // As ctddump 0.42, which joined the records of a group into one profile:
    // XXA stores one cast twice (30 levels at 1 dbar, 20 at 0.5 dbar: 50 rows
    // in 0.42), XXB the same date and position under its own code.
    let run = |n_b: usize| {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("src");
        std::fs::create_dir_all(&src).unwrap();
        write(&src, "GL_PR_CT_XXA", "XXA", &[r(1, T0, levels(1.0, 30, 1.0)), r(2, T0, levels(1.0, 20, 0.5))]);
        let mut b = r(1, T0 + 3_600_000, levels(1.0, n_b, 1.0));
        b.temp.iter_mut().for_each(|t| *t += 0.5);
        write(&src, "GL_PR_CT_XXB", "XXB", &[b]);
        let work = dir.path().join("work");
        let df = read(&chain(&src, &work, &[]));
        let drop = |pc: &str, no: u32| value(&df, pc, no, "dup_drop");
        (drop("XXA", 1), drop("XXA", 2), drop("XXB", 1), value(&df, "XXA", 2, "dup_reason"), value(&df, "XXB", 1, "dup_reason"))
    };
    // 40 levels against 50: XXB is dropped, both records of XXA stay.
    let (a1, a2, b, ra, rb) = run(40);
    assert_eq!((a1.as_str(), a2.as_str(), b.as_str()), ("false", "false", "true"));
    assert_eq!((ra.as_str(), rb.as_str()), ("record+key", "key"));
    // 60 levels against 50: both records of XXA are dropped.
    let (a1, a2, b, _, _) = run(60);
    assert_eq!((a1.as_str(), a2.as_str(), b.as_str()), ("true", "true", "false"));
}

#[test]
fn a_temperature_record_and_a_salinity_record_stay_joined() {
    let dir = tempfile::tempdir().unwrap();
    let src = dir.path().join("src");
    std::fs::create_dir_all(&src).unwrap();
    let mut t = r(1, T0, levels(1.0, 20, 1.0));
    t.psal = vec![f32::NAN; 20];
    let mut s = r(2, T0, levels(1.003, 20, 1.0));
    s.temp = vec![f32::NAN; 20];
    write(&src, "GL_PR_CT_FNCM", "FNCM", &[t, s]);
    let work = dir.path().join("work");
    let df = read(&chain(&src, &work, &[]));
    assert_eq!(profiles(&df, "FNCM"), [(1, 40, "1,2".to_string())]);
    let recs = tsv_rows(&work.join("up/t.records.tsv"));
    assert!(recs.iter().all(|r| r["case"] == "kept_joined"), "{recs:?}");
}

#[test]
fn a_record_of_pressures_only_is_split_off() {
    // FNBA in Arctic GL NRT: a record holds only the pressures of another
    // (shifted a few hundredths), with no temperature or salinity. It is split
    // off, and `dropna` drops it later.
    let dir = tempfile::tempdir().unwrap();
    let src = dir.path().join("src");
    std::fs::create_dir_all(&src).unwrap();
    // Stored first, the bare record still does not keep the number: the
    // record with data does.
    let mut bare = r(1, T0, levels(2.02, 30, 1.0));
    bare.temp = vec![f32::NAN; 30];
    bare.psal = vec![f32::NAN; 30];
    let full = r(2, T0, levels(2.0, 30, 1.0));
    write(&src, "GL_PR_CT_FNBA", "FNBA", &[bare, full]);
    let work = dir.path().join("work");
    let df = read(&chain(&src, &work, &[]));
    assert_eq!(profiles(&df, "FNBA"), [(1, 30, "2".to_string()), (2, 30, "1".to_string())]);
    let recs = tsv_rows(&work.join("up/t.records.tsv"));
    assert!(recs.iter().all(|r| r["case"] == "split"), "{recs:?}");
}

#[test]
fn a_temperature_only_copy_is_split_off_and_the_full_record_keeps_the_number() {
    // FNFP in Mediterranean GL NRT: the cast stored twice, once with
    // temperature only (first), once with temperature and salinity, pressures
    // a few hundredths apart. Nothing is lost by splitting: the full record
    // keeps the number, the copy is a duplicate.
    let dir = tempfile::tempdir().unwrap();
    let src = dir.path().join("src");
    std::fs::create_dir_all(&src).unwrap();
    let mut t_only = r(1, T0, levels(1.0, 25, 1.0));
    t_only.psal = vec![f32::NAN; 25];
    let full = r(2, T0, levels(1.04, 25, 1.0));
    write(&src, "GL_PR_CT_FNFP", "FNFP", &[t_only, full]);
    let work = dir.path().join("work");
    let df = read(&chain(&src, &work, &[]));
    assert_eq!(profiles(&df, "FNFP"), [(1, 25, "2".to_string()), (2, 25, "1".to_string())]);
    assert_eq!(value(&df, "FNFP", 2, "dup_reason"), "record");
    assert_eq!(value(&df, "FNFP", 1, "dup_keep"), "true");
}

#[test]
fn the_same_data_under_another_code_is_a_duplicate() {
    let dir = tempfile::tempdir().unwrap();
    let src = dir.path().join("src");
    std::fs::create_dir_all(&src).unwrap();
    // The same 12 levels under two codes, 0.0076 degrees apart in longitude,
    // one with pressures converted from depth (0.2 against 0.2018 dbar).
    let a = r(1, T0, levels(0.2, 12, 1.6));
    let mut b = r(1, T0, a.pres.iter().map(|p| p * 1.009).collect());
    (b.temp, b.psal) = (a.temp.clone(), a.psal.clone());
    b.lon += 0.0076;
    // Different water at the same place and time: not a duplicate.
    let mut c = r(1, T0, levels(0.2, 12, 1.6));
    c.temp.iter_mut().for_each(|t| *t += 0.5);
    c.lon -= 0.0076;
    write(&src, "ARH170117", "ARH170117", &[a]);
    write(&src, "EXEC004A", "EXEC004A", &[b]);
    write(&src, "OTHER", "OTHER", &[c]);
    let work = dir.path().join("work");
    let df = read(&chain(&src, &work, &[]));
    assert_eq!(value(&df, "ARH170117", 1, "dup_reason"), "values");
    assert_eq!(value(&df, "EXEC004A", 1, "dup_reason"), "values");
    assert_eq!(value(&df, "ARH170117", 1, "dup_keep"), "true", "first in the file");
    assert_eq!(value(&df, "EXEC004A", 1, "dup_keep"), "false");
    assert_eq!(value(&df, "EXEC004A", 1, "dup_drop"), "false", "linked, not dropped");
    assert_eq!(value(&df, "OTHER", 1, "is_dup"), "false");
    let pairs = tsv_rows(&work.join("pairs.tsv"));
    assert_eq!(pairs.len(), 1);
    assert_eq!((pairs[0]["reason"].as_str(), pairs[0]["n_matched"].as_str()), ("values", "12"));

    // compare counts the group once; with --all-linked both codes.
    let other = work.join("none.parquet");
    write(&work, "none", "NONE", &[r(1, T0 + 5 * DAY, levels(1.0, 10, 1.0))]);
    let cmp = |extra: &[&str]| {
        let (out, dup) = (work.join("cmp.tsv"), work.join("dup.parquet"));
        let mut args = vec!["compare"];
        args.extend_from_slice(extra);
        args.extend([dup.to_str().unwrap(), other.to_str().unwrap(), out.to_str().unwrap()]);
        dispatch(&args);
        tsv_rows(&out)
    };
    // The second row has the marked file as its reference.
    assert_eq!(cmp(&[])[1]["ref_profiles"], "2");
    assert_eq!(cmp(&["--all-linked"])[1]["ref_profiles"], "3");

    // Off, they are not linked (their keys differ).
    let plain = work.join("plain.parquet");
    dispatch(&[
        "markdup",
        "--no-values",
        work.join("passed.parquet").to_str().unwrap(),
        plain.to_str().unwrap(),
        work.join("plain.tsv").to_str().unwrap(),
    ]);
    assert_eq!(value(&read(&plain), "EXEC004A", 1, "is_dup"), "false");
}

#[test]
fn a_repeated_level_is_marked_and_kept() {
    let dir = tempfile::tempdir().unwrap();
    let src = dir.path().join("src");
    std::fs::create_dir_all(&src).unwrap();
    // 20 levels; 3 dbar is stored again with the same values, 5 dbar twice
    // more: once with another temperature, once as a copy.
    let mut p = levels(1.0, 20, 1.0);
    p.insert(3, 3.0);
    p.insert(6, 5.0);
    p.insert(7, 5.0);
    let mut a = r(1, T0, p);
    a.temp[6] += 0.2;
    write(&src, "REP", "REPT", &[a]);
    let work = dir.path().join("work");
    let dup = chain(&src, &work, &[]);
    let marks = |df: &DataFrame| {
        let d = df.clone().lazy().select([col("obs_dup"), col("obs_dup_of").cast(DataType::String)]).collect().unwrap();
        let m: Vec<String> = d.column("obs_dup").unwrap().str().unwrap().into_no_null_iter().map(String::from).collect();
        let of: Vec<String> = d.column("obs_dup_of").unwrap().str().unwrap().iter().map(|v| v.unwrap_or("").to_string()).collect();
        (m, of)
    };
    let (m, of) = marks(&read(&dup));
    assert_eq!(m.len(), 23, "no level dropped");
    let at = |i: usize| (m[i].as_str(), of[i].as_str());
    assert_eq!(at(2), ("", ""));
    assert_eq!(at(3), ("copy", "3"));
    assert_eq!(at(5), ("", ""));
    assert_eq!(at(6), ("pres", "6"));
    assert_eq!(at(7), ("copy", "6"), "set against the first level of the pressure");
    assert_eq!(m.iter().filter(|s| !s.is_empty()).count(), 3);

    // dedup keeps every level and its mark.
    let out = work.join("dedup.parquet");
    dispatch(&["dedup", dup.to_str().unwrap(), out.to_str().unwrap()]);
    assert_eq!(marks(&read(&out)), (m, of));
}
