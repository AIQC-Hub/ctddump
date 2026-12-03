//! `markpass`: every profile marked `down`, `up` or `mixed` (`cast_pass`), with
//! the tests that found a mixed one (`mixed_by`). By default the upcasts
//! `markpres` separates are kept as `up` profiles; `--upcast drop` (and
//! `droppres`) drops them as 0.38 to 0.40 did.

mod upcast_fixtures;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use polars::prelude::*;
use upcast_fixtures::*;

fn with(prefix: &Path, suffix: &str) -> PathBuf {
    PathBuf::from(format!("{}{}", prefix.display(), suffix))
}

fn tsv_rows(path: &Path) -> Vec<BTreeMap<String, String>> {
    let text = std::fs::read_to_string(path).unwrap();
    let mut lines = text.lines();
    let head: Vec<String> = lines.next().unwrap().split('\t').map(String::from).collect();
    lines.map(|l| head.iter().cloned().zip(l.split('\t').map(String::from)).collect()).collect()
}

/// markpres, concat convert, markpass (keep unless `extra` says otherwise).
fn pipeline(src: &Path, out: &Path, mark: &[&str], pass: &[&str]) -> PathBuf {
    let work = out.with_file_name(format!("{}-work", out.file_stem().unwrap().to_str().unwrap()));
    let _ = std::fs::remove_dir_all(&work);
    let marked = work.join("marked");
    let merged = work.join("merged.parquet");
    let mut m = vec!["--threads", "1"];
    m.extend_from_slice(mark);
    run_markpres(src, Some(&marked), &m);
    run_concat(&marked, &merged, &["--threads", "1"]);
    let mut a = vec!["markpass"];
    a.extend_from_slice(pass);
    a.push(merged.to_str().unwrap());
    a.push(out.to_str().unwrap());
    dispatch(&a);
    merged
}

/// `(platform, ts_ms)` -> each profile's (`cast_pass`, `mixed_by`, rows), by
/// `profile_no`.
fn marks(df: &DataFrame, platform: &str, ts_ms: i64) -> Vec<(String, String, usize)> {
    let g = df
        .clone()
        .lazy()
        .filter(col("platform_code").eq(lit(platform)).and(col("profile_timestamp").cast(DataType::Int64).eq(lit(ts_ms))))
        .group_by([col("profile_no")])
        .agg([col("cast_pass").first(), col("mixed_by").first(), col("cast_pass").n_unique().alias("k"), len().alias("n")])
        .sort(["profile_no"], Default::default())
        .collect()
        .unwrap();
    let s = |c: &str| g.column(c).unwrap().str().unwrap().into_no_null_iter().map(String::from).collect::<Vec<_>>();
    let k: Vec<u32> = g.column("k").unwrap().u32().unwrap().into_no_null_iter().collect();
    assert!(k.iter().all(|&k| k == 1), "the mark is the same on every row of a profile");
    let n: Vec<u32> = g.column("n").unwrap().u32().unwrap().into_no_null_iter().collect();
    s("cast_pass").into_iter().zip(s("mixed_by")).zip(n).map(|((a, b), n)| (a, b, n as usize)).collect()
}

fn m(pass: &str, by: &str, n: usize) -> (String, String, usize) {
    (pass.to_string(), by.to_string(), n)
}

#[test]
fn keep_separates_the_upcasts_and_marks_every_profile() {
    let (dir, src) = fixtures();
    let out = dir.path().join("out.parquet");
    let rep = dir.path().join("rep/test");
    let casts = dir.path().join("casts/test");
    pipeline(&src, &out, &[], &["--pass-report", rep.to_str().unwrap(), "--report", casts.to_str().unwrap()]);
    let df = read(&out);

    // Nothing is dropped.
    let n_src: usize = std::fs::read_dir(&src)
        .unwrap()
        .map(|e| read(&e.unwrap().path()).height())
        .sum();
    assert_eq!(df.height(), n_src);

    // The split cast: the down record and the up record, each a profile.
    assert_eq!(marks(&df, "SPLT", T0), [m("down", "", 396), m("up", "", 847)]);
    assert_eq!(marks(&df, "SPLT", T0 + 3_600_000), [m("down", "", 100), m("up", "", 120)]);
    // The full cast in one record: cut at its deepest level.
    assert_eq!(marks(&df, "FULL", T0), [m("down", "", 300), m("up", "", 147)]);
    // An up record alone, and a group of up records only: up.
    assert_eq!(marks(&df, "BTUP", T0), [m("up", "", 400)]);
    assert_eq!(marks(&df, "UPON", T0), [m("up", "", 70)]);
    // Heave and one stray level: downcasts.
    assert_eq!(marks(&df, "HEAV", T0), [m("down", "", 1001)]);
    assert_eq!(marks(&df, "STRY", T0), [m("down", "", 61)]);
    // Shallow heave is no full cast (the 5 dbar floor), but the fixtures'
    // temperature is the stored level number: once sorted, the way down (1 to
    // 4 dbar) and back (3.8 to 1.5) are two branches 10 to 20 apart, so test 4
    // finds the two passes. Real heave reads the same water twice.
    assert_eq!(marks(&df, "SHAL", T0), [m("mixed", "branches", 30)]);

    // Each profile is sorted by pressure and numbered 1..N.
    let (p, _) = profile(&df.clone().lazy().filter(col("cast_pass").eq(lit("up"))).collect().unwrap(), "FULL", T0);
    assert!(is_sorted(&p) && p.len() == 147);

    // The marks sit after `direction` when there is one, else at the end,
    // followed by the per-profile facts (0.43); the columns of markpres are
    // gone but for the record's source numbers.
    let names: Vec<String> = df.get_column_names().iter().map(|s| s.to_string()).collect();
    let facts = ctddump::markpass::FACT_COLUMNS;
    assert_eq!(&names[names.len() - facts.len() - 4..names.len() - facts.len()], ["cast_pass", "mixed_by", "pass_severity", "pass_reason"]);
    assert_eq!(&names[names.len() - facts.len()..], facts);
    // `pres_source` is null without `pres_conv`; the branches measures are
    // null on the up profiles (not tested).
    assert_eq!(df.column("pres_source").unwrap().null_count(), df.height());
    let up = df.clone().lazy().filter(col("cast_pass").eq(lit("up"))).collect().unwrap();
    assert_eq!(up.column("branches_temp_sep").unwrap().null_count(), up.height());
    assert_eq!(up.column("n_pres").unwrap().null_count(), 0);
    for c in ["upcast_outcome", "is_upcast", "src_direction", "src_pass", "src_part"] {
        assert!(df.column(c).is_err(), "{c}");
    }
    // The full cast in one record: the downcast keeps 1..k and the upcast
    // k+1..n of the record's own numbering, so the record can be put back.
    let src_obs = |pass: &str| -> (u32, Vec<u32>) {
        let g = df
            .clone()
            .lazy()
            .filter(col("platform_code").eq(lit("FULL")).and(col("cast_pass").eq(lit(pass))))
            .sort(["src_observation_no"], Default::default())
            .collect()
            .unwrap();
        let pn: Vec<u32> = g.column("src_profile_no").unwrap().u32().unwrap().into_no_null_iter().collect();
        assert!(pn.windows(2).all(|w| w[0] == w[1]));
        (pn[0], g.column("src_observation_no").unwrap().u32().unwrap().into_no_null_iter().collect())
    };
    let ((pd, d), (pu, u)) = (src_obs("down"), src_obs("up"));
    assert_eq!(pd, pu, "both profiles keep the record's profile_no");
    assert_eq!(d, (1..=300).collect::<Vec<u32>>());
    assert_eq!(u, (301..=447).collect::<Vec<u32>>());

    // The reports: counts, platforms, and the up profiles listed.
    let s = &tsv_rows(&with(&rep, ".summary.tsv"))[0];
    assert_eq!(
        (s["upcast"].as_str(), s["n_profiles"].as_str(), s["n_down"].as_str(), s["n_up"].as_str(), s["n_mixed"].as_str()),
        ("keep", "11", "5", "5", "1")
    );
    let pl = tsv_rows(&with(&rep, ".platforms.tsv"));
    let splt = pl.iter().find(|r| r["platform_code"] == "SPLT").unwrap();
    assert_eq!((splt["n_down"].as_str(), splt["n_up"].as_str()), ("2", "2"));
    // The five up profiles and SHAL (mixed).
    let pr = tsv_rows(&with(&rep, ".profiles.tsv"));
    assert_eq!(pr.len(), 6);
    let up = pr.iter().find(|r| r["platform_code"] == "SPLT" && r["n_obs"] == "847").unwrap();
    assert_eq!((up["cast_pass"].as_str(), up["src_profile_no"].as_str(), up["filename"].as_str()), ("up", "5049", "GL_PR_CT_SPLT"));
    // The cast report is still written, with the casts markpres separated.
    let cs = &tsv_rows(&with(&casts, ".summary.tsv"))[0];
    assert_eq!((cs["n_one_record"].as_str(), cs["n_split_records"].as_str()), ("1", "2"));
}

#[test]
fn drop_and_droppres_give_the_0_40_data() {
    let (dir, src) = fixtures();
    let a = dir.path().join("a.parquet");
    let b = dir.path().join("b.parquet");
    pipeline(&src, &a, &[], &["--upcast", "drop"]);
    run_pipeline(&src, &b, &["--threads", "1"], &["--threads", "1"], None);
    let (a, b) = (read(&a), read(&b));
    assert_eq!(profile(&a, "SPLT", T0).0.len(), 396);
    assert_eq!(profile(&a, "FULL", T0).0.len(), 300);
    assert_eq!(marks(&a, "SPLT", T0), [m("down", "", 396)]);
    assert_eq!(marks(&a, "BTUP", T0), [m("up", "", 400)], "an upcast with no downcast is kept, as before");
    // droppres is markpass --upcast drop.
    assert!(a.equals_missing(&b));
}

/// Two downcasts stored one after the other in one record (DBFP:2910): test 1
/// marks the profile `mixed` by `stored`, and markpres lists the record.
#[test]
fn two_passes_in_the_stored_order_are_mixed() {
    let dir = tempfile::tempdir().unwrap();
    let src = dir.path().join("src");
    std::fs::create_dir_all(&src).unwrap();
    let mut two = ramp(0.0, 170.0, 171);
    two.extend(ramp(0.0, 184.0, 185));
    let mut stray = ramp(0.2, 9.0, 44);
    stray.extend([0.1, 9.1]);
    write_file(&src, "GL_PR_CT_DBFP", "DBFP", &[rec(2910, T0, two), rec(2911, T0 + 3_600_000, stray)]);
    let out = dir.path().join("out.parquet");
    let up_rep = dir.path().join("up/test");
    pipeline(&src, &out, &["--upcast-report", up_rep.to_str().unwrap()], &[]);
    let df = read(&out);
    // `temp` traces rows here, so the sorted profile also trips tests 2 and 3.
    let got = marks(&df, "DBFP", T0);
    assert_eq!((got[0].0.as_str(), got[0].2), ("mixed", 356));
    assert!(got[0].1.starts_with("stored"), "{got:?}");
    assert_eq!(marks(&df, "DBFP", T0 + 3_600_000), [m("down", "", 46)], "one stray surface level");
    let ps = tsv_rows(&with(&up_rep, ".passes.tsv"));
    assert_eq!(ps.len(), 1);
    assert_eq!((ps[0]["profile_no"].as_str(), ps[0]["passes"].as_str()), ("2910", "down,down"));
}

/// A `D` record and an `A` record of one cast, both stored going down: the
/// marks split them (the `A` record is the upcast), unless told not to.
#[test]
fn a_and_d_records_stored_down_are_split_by_the_marks() {
    let dir = tempfile::tempdir().unwrap();
    let src = dir.path().join("src");
    std::fs::create_dir_all(&src).unwrap();
    write_file(&src, "GL_PR_CT_FMCY", "FMCY", &[rec(1, T0, ramp(2.0, 300.0, 150)), rec(2, T0, ramp(3.0, 299.0, 140))]);
    let path = src.join("GL_PR_CT_FMCY.parquet");
    let mut df = read(&path);
    let d: Vec<&str> = std::iter::repeat_n("D", 150).chain(std::iter::repeat_n("A", 140)).collect();
    df.with_column(Series::new("direction".into(), d)).unwrap();
    ParquetWriter::new(std::fs::File::create(&path).unwrap()).finish(&mut df).unwrap();

    let out = dir.path().join("out.parquet");
    let casts = dir.path().join("casts/test");
    pipeline(&src, &out, &[], &["--report", casts.to_str().unwrap()]);
    let df = read(&out);
    assert_eq!(marks(&df, "FMCY", T0), [m("down", "", 150), m("up", "", 140)]);
    let names: Vec<String> = df.get_column_names().iter().map(|s| s.to_string()).collect();
    let at = names.iter().position(|n| n == "direction").unwrap();
    assert_eq!(&names[at + 1..at + 3], ["cast_pass", "mixed_by"]);
    let cs = &tsv_rows(&with(&casts, ".summary.tsv"))[0];
    assert_eq!(cs["n_split_by_mark"], "1");
    let cp = tsv_rows(&with(&casts, ".profiles.tsv"));
    assert_eq!((cp[0]["case"].as_str(), cp[0]["profile_no_dropped"].as_str()), ("split_by_mark", "2"));

    // Without the split by marks, the two records overlap in pressure, so
    // markpres still keeps them apart (0.43): two `down` profiles.
    let out2 = dir.path().join("out2.parquet");
    pipeline(&src, &out2, &["--no-direction-split"], &[]);
    assert_eq!(marks(&read(&out2), "FMCY", T0), [m("down", "", 150), m("down", "", 140)]);
    // Without either, they are one profile, and the two passes 0.02 dbar apart
    // in pressure interleave (no test finds them here: `temp` is a row counter,
    // not water).
    let out2 = dir.path().join("out2b.parquet");
    pipeline(&src, &out2, &["--no-direction-split", "--no-split-records"], &[]);
    let df2 = read(&out2);
    assert_eq!(marks(&df2, "FMCY", T0).len(), 1);
    assert_eq!(marks(&df2, "FMCY", T0)[0].2, 290);

    // In drop mode, the A record is dropped like any separated upcast.
    let out3 = dir.path().join("out3.parquet");
    pipeline(&src, &out3, &[], &["--upcast", "drop"]);
    assert_eq!(marks(&read(&out3), "FMCY", T0), [m("down", "", 150)]);
}

/// One merged profile: platform, `profile_no`, pressure, temperature, salinity.
type Merged<'a> = (&'a str, u32, Vec<f32>, Vec<f32>, Vec<f32>);

/// A merged file written directly: one profile per case, sorted by pressure.
fn write_merged(path: &Path, profiles: &[Merged]) {
    let (mut pc, mut pn, mut obs, mut ts, mut pres, mut temp, mut psal) =
        (vec![], vec![], vec![], vec![], vec![], vec![], vec![]);
    for (code, no, p, t, s) in profiles {
        for i in 0..p.len() {
            pc.push(code.to_string());
            pn.push(*no);
            obs.push(i as u32 + 1);
            ts.push(T0 + *no as i64 * 3_600_000);
            pres.push(p[i]);
            temp.push(t[i]);
            psal.push(s[i]);
        }
    }
    let n = pc.len();
    let ts = Series::new("profile_timestamp".into(), ts).cast(&DataType::Datetime(TimeUnit::Milliseconds, None)).unwrap();
    let mut df = DataFrame::new(vec![
        Series::new("platform_code".into(), pc),
        Series::new("profile_no".into(), pn),
        ts,
        Series::new("observation_no".into(), obs),
        Series::new("longitude".into(), vec![7.3f32; n]),
        Series::new("latitude".into(), vec![43.6f32; n]),
        Series::new("temp".into(), temp),
        Series::new("psal".into(), psal),
        Series::new("pres".into(), pres),
    ])
    .unwrap();
    ParquetWriter::new(std::fs::File::create(path).unwrap()).finish(&mut df).unwrap();
}

/// A smooth temperature and salinity profile at `p`, shifted by `d`.
fn water(p: &[f32], d: f32) -> (Vec<f32>, Vec<f32>) {
    (p.iter().map(|p| 15.0 - p / 30.0 + d).collect(), p.iter().map(|p| 37.0 + p / 300.0 + d).collect())
}

/// Two passes merged by pressure: the second half a level deeper, `d` warmer.
fn interleaved(n: usize, d: f32) -> (Vec<f32>, Vec<f32>, Vec<f32>) {
    let mut v: Vec<(f32, f32, f32)> = Vec::new();
    for (shift, off) in [(0.0, 0.0), (0.5, d)] {
        let p: Vec<f32> = (0..n).map(|i| 1.0 + i as f32 + shift).collect();
        let (t, s) = water(&p, off);
        v.extend(p.into_iter().zip(t).zip(s).map(|((p, t), s)| (p, t, s)));
    }
    v.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap());
    (v.iter().map(|x| x.0).collect(), v.iter().map(|x| x.1).collect(), v.iter().map(|x| x.2).collect())
}

#[test]
fn repeats_and_zigzags_mark_merged_profiles() {
    let dir = tempfile::tempdir().unwrap();
    let merged = dir.path().join("merged.parquet");
    // One clean profile.
    let p: Vec<f32> = (1..=100).map(|i| i as f32).collect();
    let (t, s) = water(&p, 0.0);
    // Two passes on the same levels: every pressure twice, 0.05 apart.
    let mut rp = Vec::new();
    for &v in &p {
        rp.extend([v, v]);
    }
    let rt: Vec<f32> = rp.iter().enumerate().map(|(i, p)| 15.0 - p / 30.0 + if i % 2 == 1 { 0.05 } else { 0.0 }).collect();
    let rs: Vec<f32> = rp.iter().map(|p| 37.0 + p / 300.0).collect();
    // Two passes on different levels, 0.1 apart.
    let (zp, zt, zs) = interleaved(100, 0.1);
    write_merged(&merged, &[("A", 1, p, t, s), ("A", 2, rp, rt, rs), ("A", 3, zp, zt, zs)]);

    let out = dir.path().join("out.parquet");
    let rep = dir.path().join("rep/test");
    dispatch(&["markpass", "--pass-report", rep.to_str().unwrap(), merged.to_str().unwrap(), out.to_str().unwrap()]);
    let df = read(&out);
    assert_eq!(marks(&df, "A", T0 + 3_600_000), [m("down", "", 100)]);
    // Passes on the same levels also alternate about the line between
    // neighbours, so test 3 finds them too (as EGES:121).
    // Test 4 finds the second: two smooth branches 0.1 apart. The first, 0.05
    // apart, is under 4 steps of these values' resolution (0.0167, a step of
    // the smooth ramp) on regular pressure steps, so test 4 leaves it (0.43).
    assert_eq!(marks(&df, "A", T0 + 7_200_000), [m("mixed", "repeat+zigzag", 200)]);
    assert_eq!(marks(&df, "A", T0 + 10_800_000), [m("mixed", "zigzag+branches", 200)]);

    let pr = tsv_rows(&with(&rep, ".profiles.tsv"));
    assert_eq!(pr.len(), 2);
    assert_eq!((pr[0]["n_repeat"].as_str(), pr[0]["n_temp"].as_str()), ("100", "200"));
    assert!(pr[1]["zigzag_temp_run"].parse::<usize>().unwrap() >= 190);
    assert!(pr[1]["zigzag_psal_run"].parse::<usize>().unwrap() >= 190);
    let s = &tsv_rows(&with(&rep, ".summary.tsv"))[0];
    assert_eq!((s["n_mixed"].as_str(), s["n_repeat"].as_str(), s["n_zigzag"].as_str()), ("2", "1", "2"));

    assert_eq!((s["n_branches"].as_str(), s["n_dense"].as_str()), ("1", "0"));
    assert!(pr[1]["branches_temp_ratio"].parse::<f64>().unwrap() < 0.1);

    // The settings are options: a larger offset misses the zigzag, a larger
    // separation the branches.
    let out2 = dir.path().join("out2.parquet");
    dispatch(&["markpass", "--zigzag-min-offset", "0.2", merged.to_str().unwrap(), out2.to_str().unwrap()]);
    assert_eq!(marks(&read(&out2), "A", T0 + 10_800_000), [m("mixed", "branches", 200)]);
    let out3 = dir.path().join("out3.parquet");
    dispatch(&[
        "markpass",
        "--zigzag-min-offset",
        "0.2",
        "--branches-min-sep",
        "0.2",
        merged.to_str().unwrap(),
        out3.to_str().unwrap(),
    ]);
    assert_eq!(marks(&read(&out3), "A", T0 + 10_800_000), [m("down", "", 200)]);
}

#[test]
fn dense_skips_a_catch_all_code() {
    // 21 casts on a 1 dbar grid and one at twice their density on irregular
    // steps, under a ship's code and under SHIP: test 5 marks the dense one,
    // but not under SHIP (a catch-all code), unless --dense-skip says otherwise.
    let dir = tempfile::tempdir().unwrap();
    let merged = dir.path().join("merged.parquet");
    let mut profiles: Vec<Merged> = Vec::new();
    for code in ["SHIP", "VESSEL"] {
        for no in 1..=21 {
            let p: Vec<f32> = (1..=60).map(|i| i as f32).collect();
            let (t, s) = water(&p, 0.0);
            profiles.push((code, no, p, t, s));
        }
        let p: Vec<f32> = (0..120).map(|i| 1.0 + (i / 2) as f32 + if i % 2 == 1 { 0.2 } else { 0.0 }).collect();
        let (t, s) = water(&p, 0.0);
        profiles.push((code, 22, p, t, s));
    }
    write_merged(&merged, &profiles);
    let run = |extra: &[&str], name: &str| {
        let out = dir.path().join(name);
        let mut args = vec!["markpass"];
        args.extend(extra);
        args.extend([merged.to_str().unwrap(), out.to_str().unwrap()]);
        dispatch(&args);
        read(&out)
    };
    let df = run(&[], "a.parquet");
    assert_eq!(marks(&df, "VESSEL", T0 + 22 * 3_600_000), [m("mixed", "dense", 120)]);
    assert_eq!(marks(&df, "SHIP", T0 + 22 * 3_600_000), [m("down", "", 120)]);
    let df = run(&["--dense-skip", ""], "b.parquet");
    assert_eq!(marks(&df, "SHIP", T0 + 22 * 3_600_000), [m("mixed", "dense", 120)]);
    let df = run(&["--dense-skip", "SHIP,VESSEL"], "c.parquet");
    assert_eq!(marks(&df, "VESSEL", T0 + 22 * 3_600_000), [m("down", "", 120)]);
}

#[test]
fn repeats_do_not_mark_an_upcast_unless_asked() {
    let dir = tempfile::tempdir().unwrap();
    let merged = dir.path().join("merged.parquet");
    // A climb sampled densely: every pressure twice, the temperature falling
    // smoothly (as the glider upcasts FMCY and FGTO). Test 2 counts 100 of 200
    // levels; test 3 sees no zigzag.
    let dense = || {
        let p: Vec<f32> = (0..200).map(|i| (i / 2) as f32 + 1.0).collect();
        let t: Vec<f32> = (0..200).map(|i| 15.0 - i as f32 * 0.02).collect();
        let s: Vec<f32> = p.iter().map(|p| 37.0 + p / 300.0).collect();
        (p, t, s)
    };
    let ((p1, t1, s1), (p2, t2, s2)) = (dense(), dense());
    write_merged(&merged, &[("A", 1, p1, t1, s1), ("A", 2, p2, t2, s2)]);
    // Profile 1 a downcast, profile 2 an upcast.
    let mut df = read(&merged);
    let pass: Vec<&str> = df.column("profile_no").unwrap().u32().unwrap().into_iter()
        .map(|n| if n == Some(2) { "up" } else { "down" }).collect();
    df.with_column(Series::new("src_pass".into(), pass)).unwrap();
    ParquetWriter::new(std::fs::File::create(&merged).unwrap()).finish(&mut df).unwrap();

    let out = dir.path().join("out.parquet");
    let rep = dir.path().join("rep/test");
    dispatch(&["markpass", "--pass-report", rep.to_str().unwrap(), merged.to_str().unwrap(), out.to_str().unwrap()]);
    let df = read(&out);
    assert_eq!(marks(&df, "A", T0 + 3_600_000), [m("mixed", "repeat", 200)]);
    assert_eq!(marks(&df, "A", T0 + 7_200_000), [m("up", "", 200)]);
    // The upcast is still listed, with its repeats.
    let pr = tsv_rows(&with(&rep, ".profiles.tsv"));
    let up: Vec<_> = pr.iter().filter(|r| r["cast_pass"] == "up").collect();
    assert_eq!((up.len(), up[0]["n_repeat"].as_str()), (1, "100"));
    let s = &tsv_rows(&with(&rep, ".summary.tsv"))[0];
    assert_eq!((s["repeat_up"].as_str(), s["n_up"].as_str(), s["n_repeat"].as_str()), ("false", "1", "1"));

    // --repeat-up runs the test on upcasts too.
    let out2 = dir.path().join("out2.parquet");
    dispatch(&["markpass", "--repeat-up", merged.to_str().unwrap(), out2.to_str().unwrap()]);
    assert_eq!(marks(&read(&out2), "A", T0 + 7_200_000), [m("mixed", "repeat", 200)]);
}

#[test]
fn markpass_refuses_marked_or_scattered_input() {
    let dir = tempfile::tempdir().unwrap();
    let merged = dir.path().join("merged.parquet");
    let p: Vec<f32> = (1..=10).map(|i| i as f32).collect();
    let (t, s) = water(&p, 0.0);
    // Profile 1 split by profile 2.
    write_merged(
        &merged,
        &[("A", 1, p[..5].to_vec(), t[..5].to_vec(), s[..5].to_vec()), ("A", 2, p.clone(), t.clone(), s.clone()), ("A", 1, p[5..].to_vec(), t[5..].to_vec(), s[5..].to_vec())],
    );
    let out = dir.path().join("out.parquet");
    let args: Vec<String> = ["markpass", merged.to_str().unwrap(), out.to_str().unwrap()].iter().map(|s| s.to_string()).collect();
    let err = ctddump::handle_dispatch(&args).unwrap_err().to_string();
    assert!(err.contains("not contiguous"), "{err}");

    // Drop mode needs markpres's columns.
    let args: Vec<String> =
        ["markpass", "--upcast", "drop", merged.to_str().unwrap(), out.to_str().unwrap()].iter().map(|s| s.to_string()).collect();
    assert!(ctddump::handle_dispatch(&args).unwrap_err().to_string().contains("is_upcast"));

    // A file marked before is refused.
    let ok = dir.path().join("ok.parquet");
    write_merged(&ok, &[("A", 1, p.clone(), t.clone(), s.clone())]);
    dispatch(&["markpass", ok.to_str().unwrap(), out.to_str().unwrap()]);
    let again = dir.path().join("again.parquet");
    let args: Vec<String> = ["markpass", out.to_str().unwrap(), again.to_str().unwrap()].iter().map(|s| s.to_string()).collect();
    assert!(ctddump::handle_dispatch(&args).unwrap_err().to_string().contains("marked before"));
}

/// markdup and dedup key an `up` profile apart: a downcast and its own upcast
/// share platform, time and position but are not duplicates.
#[test]
fn dedup_keeps_a_downcast_and_its_upcast() {
    let (dir, src) = fixtures();
    let out = dir.path().join("out.parquet");
    pipeline(&src, &out, &[], &[]);
    // markdup reads profile_time, which the fixtures do not write. One platform
    // only: every fixture shares T0 and one position, so the platforms would be
    // duplicates of each other.
    let mut df = read(&out).lazy().filter(col("platform_code").eq(lit("SPLT"))).collect().unwrap();
    let days = (df.column("profile_timestamp").unwrap().cast(&DataType::Int64).unwrap().cast(&DataType::Float64).unwrap()
        / 86_400_000.0)
        .with_name("profile_time".into());
    df.with_column(days).unwrap();
    ParquetWriter::new(std::fs::File::create(&out).unwrap()).finish(&mut df).unwrap();
    let md = dir.path().join("md.parquet");
    let dups = dir.path().join("dups.tsv");
    let dd = dir.path().join("dd.parquet");
    dispatch(&["markdup", out.to_str().unwrap(), md.to_str().unwrap(), dups.to_str().unwrap()]);
    dispatch(&["dedup", md.to_str().unwrap(), dd.to_str().unwrap()]);
    let df = read(&dd);
    // The two casts of one day are duplicates of each other (date-only key):
    // the longer downcast and the longer upcast are kept, side by side.
    assert_eq!(marks(&df, "SPLT", T0), [m("down", "", 396), m("up", "", 847)]);
    assert!(marks(&df, "SPLT", T0 + 3_600_000).is_empty());
}

/// `report parquet` counts the up and mixed profiles, and lists the marks per
/// profile, when the file has them.
#[test]
fn report_parquet_counts_the_marks() {
    let dir = tempfile::tempdir().unwrap();
    let merged = dir.path().join("merged.parquet");
    let p: Vec<f32> = (1..=100).map(|i| i as f32).collect();
    let (t, s) = water(&p, 0.0);
    let (zp, zt, zs) = interleaved(100, 0.1);
    write_merged(&merged, &[("A", 1, p, t, s), ("A", 3, zp, zt, zs)]);
    let out = dir.path().join("out.parquet");
    dispatch(&["markpass", merged.to_str().unwrap(), out.to_str().unwrap()]);
    let mut df = read(&out);
    // time_qc and position_qc, which the report reads.
    let n = df.height();
    df.with_column(Series::new("time_qc".into(), vec!["1"; n])).unwrap();
    df.with_column(Series::new("position_qc".into(), vec!["1"; n])).unwrap();
    ParquetWriter::new(std::fs::File::create(&out).unwrap()).finish(&mut df).unwrap();
    for level in ["global", "platform"] {
        let tsv = dir.path().join(format!("{level}.tsv"));
        dispatch(&["report", "parquet", "--level", level, out.to_str().unwrap(), tsv.to_str().unwrap()]);
        let r = &tsv_rows(&tsv)[0];
        assert_eq!((r["n_profiles"].as_str(), r["up_profiles"].as_str(), r["mixed_profiles"].as_str()), ("2", "0", "1"), "{level}");
        // No direction column: the mixed profile is an error, no variable.
        assert_eq!((r["error_profiles"].as_str(), r["warning_profiles"].as_str()), ("1", "0"), "{level}");
    }
    let tsv = dir.path().join("profile.tsv");
    dispatch(&["report", "parquet", "--level", "profile", out.to_str().unwrap(), tsv.to_str().unwrap()]);
    let r = tsv_rows(&tsv);
    assert_eq!((r[1]["cast_pass"].as_str(), r[1]["mixed_by"].as_str()), ("mixed", "zigzag+branches"));
    assert_eq!((r[1]["pass_severity"].as_str(), r[1]["pass_reason"].as_str()), ("error", "no_variable"));
    assert_eq!((r[0]["pass_severity"].as_str(), r[0]["pass_reason"].as_str()), ("", ""));
}
