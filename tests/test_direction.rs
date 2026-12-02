//! The per-profile direction mark (`DIRECTION`: `A` ascending, `D` descending,
//! `U` unknown, `" "` fill): `convert` reads it into `direction`, `markpres`
//! carries it per observation as `src_direction` and reports it beside the
//! pressures, and the pressures alone still decide which pass is kept.

mod upcast_fixtures;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use ctddump::handle_dispatch;
use netcdf::types::NcVariableType;
use netcdf::NcTypeDescriptor;
use polars::prelude::*;
use upcast_fixtures::*;

#[repr(transparent)]
#[derive(Copy, Clone)]
struct NcChar(i8);

unsafe impl NcTypeDescriptor for NcChar {
    fn type_descriptor() -> NcVariableType {
        NcVariableType::Char
    }
}

fn with(prefix: &Path, suffix: &str) -> PathBuf {
    PathBuf::from(format!("{}{}", prefix.display(), suffix))
}

fn args(v: &[&str]) -> Vec<String> {
    v.iter().map(|s| s.to_string()).collect()
}

fn convert(target: &str, src: &str) -> DataFrame {
    let dir = tempfile::tempdir().unwrap();
    let dest = dir.path().join("out.parquet");
    handle_dispatch(&args(&["convert", target, src, dest.to_str().unwrap()])).expect("conversion should succeed");
    read(&dest)
}

/// `profile_no` -> the set of `direction` values of its rows (`null` for a
/// null: the file has no direction variable).
fn marks_by_profile(df: &DataFrame) -> BTreeMap<u32, Vec<String>> {
    let pn = df.column("profile_no").unwrap().u32().unwrap();
    let dir = df.column("direction").unwrap().str().unwrap();
    let mut m: BTreeMap<u32, Vec<String>> = BTreeMap::new();
    for (p, d) in pn.into_iter().zip(dir) {
        let v = m.entry(p.unwrap()).or_default();
        let d = d.unwrap_or("null").to_string();
        if !v.contains(&d) {
            v.push(d);
        }
    }
    m
}

fn all_marks(df: &DataFrame) -> Vec<String> {
    let mut v: Vec<String> = marks_by_profile(df).into_values().flatten().collect();
    v.sort();
    v.dedup();
    v
}

// ── convert ──────────────────────────────────────────────────────────────────

/// A file with `DIRECTION`: each profile's mark is tiled over its rows, in a
/// String column right after `position_qc`.
#[test]
fn convert_reads_direction_where_the_file_has_it() {
    let df = convert("nrt_gl", "./tests/test_data/GL_PR_CT_EXEC004K.nc");
    let names: Vec<&str> = df.get_column_names().iter().map(|s| s.as_str()).collect();
    let at = names.iter().position(|n| *n == "position_qc").unwrap();
    assert_eq!(names[at + 1], "direction");
    assert_eq!(df.column("direction").unwrap().dtype(), &DataType::String);
    assert_eq!(all_marks(&df), ["U"]);

    let df = convert("nrt_mo", "./tests/test_data/MO_PR_CT_SicilyChannel_2017.nc");
    assert_eq!(all_marks(&df), ["D"]);

    // CORA (the legacy layout here): DIRECTION(N_PROF) = "DDD  ", two fills.
    let df = convert("cora_legacy", "./tests/test_data/CO_DMQCGL01_20201010_PR_CT.nc");
    let m = marks_by_profile(&df);
    assert_eq!(m.len(), 5);
    for (p, v) in &m {
        let want = if *p <= 3 { "D" } else { "" };
        assert_eq!(v, &[want], "profile {p}");
    }
}

/// A file without `DIRECTION` gets the column, null (a fill cell is `""`).
#[test]
fn convert_writes_null_without_the_variable() {
    for (target, src) in [
        ("nrt_bo", "./tests/test_data/BO_PR_CT_KBH1723.nc"),
        ("nrt_ar", "./tests/test_data/AR_PR_CT_58KN.nc"),
        ("cora", "./tests/test_data/CO_DMQCGL01_19861204_PR_CT.nc"),
    ] {
        let df = convert(target, src);
        assert!(df.height() > 0);
        assert_eq!(all_marks(&df), ["null"], "{src}");
        assert_eq!(df.column("direction").unwrap().dtype(), &DataType::String);
    }
}

/// An NRT-style file with one profile per mark: `A`, `D`, `U`, the fill and a
/// stray character. `direction` may be written in another shape, which is then
/// left empty rather than misread.
fn write_nrt(path: &Path, direction: Option<(&[&str], &[u8])>) {
    let n = 5;
    let mut f = netcdf::create(path).unwrap();
    f.add_dimension("TIME", n).unwrap();
    f.add_dimension("DEPTH", 2).unwrap();
    f.add_dimension("STRLEN", 2).unwrap();
    f.add_attribute("platform_code", "TESTPLAT").unwrap();
    let mut t = f.add_variable::<f64>("TIME", &["TIME"]).unwrap();
    t.put_values(&[20_000.0, 20_001.0, 20_002.0, 20_003.0, 20_004.0], ..).unwrap();
    for name in ["LATITUDE", "LONGITUDE"] {
        let mut v = f.add_variable::<f32>(name, &["TIME"]).unwrap();
        v.put_values(&[60.0f32; 5], ..).unwrap();
    }
    for name in ["TEMP", "PSAL", "PRES"] {
        let mut v = f.add_variable::<f32>(name, &["TIME", "DEPTH"]).unwrap();
        v.put_values(&[1.0f32, 2.0, 1.0, 2.0, 1.0, 2.0, 1.0, 2.0, 1.0, 2.0], ..).unwrap();
    }
    if let Some((dims, cells)) = direction {
        let mut v = f.add_variable_with_type("DIRECTION", dims, &NcVariableType::Char).unwrap();
        v.put_attribute("_FillValue", " ").ok();
        let cells: Vec<NcChar> = cells.iter().map(|&b| NcChar(b as i8)).collect();
        v.put_values(&cells, ..).unwrap();
    }
}

#[test]
fn convert_maps_marks_fill_and_junk() {
    let dir = tempfile::tempdir().unwrap();
    let nc = dir.path().join("XX_PR_CT_DIR.nc");
    write_nrt(&nc, Some((&["TIME"], b"ADU x")));
    let m = marks_by_profile(&convert("nrt_gl", nc.to_str().unwrap()));
    let got: Vec<&str> = m.values().map(|v| v[0].as_str()).collect();
    assert_eq!(got, ["A", "D", "U", "", ""]);

    // A two-dimensional DIRECTION is not a per-profile mark: null, as for no
    // variable.
    let nc2 = dir.path().join("XX_PR_CT_DIR2.nc");
    write_nrt(&nc2, Some((&["TIME", "STRLEN"], b"AADDUU  xx")));
    assert_eq!(all_marks(&convert("nrt_gl", nc2.to_str().unwrap())), ["null"]);
}

/// `batch convert` writes the column too.
#[test]
fn batch_convert_reads_direction() {
    let src = tempfile::tempdir().unwrap();
    for f in ["MO_PR_CT_SicilyChannel_2017.nc", "MO_PR_CT_SardiniaChannel_2008.nc"] {
        std::fs::copy(format!("./tests/test_data/{f}"), src.path().join(f)).unwrap();
    }
    let out = tempfile::tempdir().unwrap();
    handle_dispatch(&args(&[
        "batch", "convert", "nrt_mo", "--output", out.path().to_str().unwrap(), src.path().to_str().unwrap(),
    ]))
    .unwrap();
    for stem in ["MO_PR_CT_SicilyChannel_2017", "MO_PR_CT_SardiniaChannel_2008"] {
        assert_eq!(all_marks(&read(&out.path().join(format!("{stem}.parquet")))), ["D"], "{stem}");
    }
}

/// The `generic` format reads `DIRECTION` by default; `[variables] direction`
/// names another variable, or `""` for none.
#[test]
fn generic_reads_direction() {
    let dir = tempfile::tempdir().unwrap();
    let nc = dir.path().join("own.nc");
    write_nrt(&nc, Some((&["TIME"], b"DDAAU")));
    let map = dir.path().join("map.toml");
    std::fs::write(&map, "layout = \"time-depth\"\ntime_units = \"days since 1950-01-01 00:00:00\"\n").unwrap();
    let dest = dir.path().join("own.parquet");
    handle_dispatch(&args(&[
        "convert", "generic", "--config", map.to_str().unwrap(), nc.to_str().unwrap(), dest.to_str().unwrap(),
    ]))
    .unwrap();
    let got: Vec<String> = marks_by_profile(&read(&dest)).into_values().map(|v| v[0].clone()).collect();
    assert_eq!(got, ["D", "D", "A", "A", "U"]);

    // An empty name says the file has no marks: null.
    std::fs::write(&map, "layout = \"time-depth\"\ntime_units = \"days since 1950-01-01 00:00:00\"\n[variables]\ndirection = \"\"\n").unwrap();
    handle_dispatch(&args(&[
        "convert", "generic", "--config", map.to_str().unwrap(), nc.to_str().unwrap(), dest.to_str().unwrap(),
    ]))
    .unwrap();
    assert_eq!(all_marks(&read(&dest)), ["null"]);
}

// ── markpres, concat, droppres ───────────────────────────────────────────────

/// Write one per-file Parquet with a `direction` column, one mark per record
/// (`-` writes null: no direction variable).
fn write_marked(dir: &Path, stem: &str, platform: &str, recs: &[(Rec, &str)]) {
    let plain: Vec<Rec> =
        recs.iter().map(|(r, _)| Rec { profile_no: r.profile_no, ts_ms: r.ts_ms, lon: r.lon, lat: r.lat, pres: r.pres.clone() }).collect();
    write_file(dir, stem, platform, &plain);
    let path = dir.join(format!("{stem}.parquet"));
    let mut df = read(&path);
    let dir_col: Vec<Option<&str>> =
        recs.iter().flat_map(|(r, d)| std::iter::repeat_n((*d != "-").then_some(*d), r.pres.len())).collect();
    df.with_column(Series::new("direction".into(), dir_col)).unwrap();
    ParquetWriter::new(std::fs::File::create(&path).unwrap()).finish(&mut df).unwrap();
}

/// A split cast stored as a D downcast record and an A upcast record (as the
/// Mediterranean global product stores them), a downcast marked A (as FNCM's
/// single records are), a full cast in one record marked D, a downcast from a
/// file with no direction variable (NONE), and one with a fill cell (FILL).
fn direction_sources() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let src = dir.path().join("src");
    std::fs::create_dir_all(&src).unwrap();
    let mut full = ramp(2.0, 300.0, 100);
    full.extend(ramp(295.0, 5.0, 60));
    write_marked(
        &src,
        "GL_PR_CT_FGTO",
        "FGTO",
        &[
            (rec(5048, T0, ramp(5.5, 330.9, 396)), "D"),
            (rec(5049, T0, ramp(330.9, 4.3, 847)), "A"),
            (rec(6000, T0 + 3_600_000, ramp(3.0, 250.0, 80)), "A"),
            (rec(6001, T0 + 7_200_000, full), "D"),
        ],
    );
    write_marked(&src, "GL_PR_CT_NONE", "NONE", &[(rec(1, T0, ramp(1.0, 100.0, 50)), "-")]);
    write_marked(&src, "GL_PR_CT_FILL", "FILL", &[(rec(1, T0, ramp(1.0, 100.0, 50)), "")]);
    (dir, src)
}

fn tsv_rows(path: &Path) -> Vec<BTreeMap<String, String>> {
    let t = read_tsv(path);
    t[1..].iter().map(|r| t[0].iter().cloned().zip(r.iter().cloned()).collect()).collect()
}

#[test]
fn markpres_carries_and_reports_the_marks() {
    let (guard, src) = direction_sources();
    let root = guard.path();
    let out = root.join("out.parquet");
    let mark_rep = root.join("report/upcast/test");
    let order_rep = root.join("report/checkpres/test");
    let merged = run_pipeline(
        &src,
        &out,
        &["--threads", "1", "--upcast-report", mark_rep.to_str().unwrap(), "--order-report", order_rep.to_str().unwrap()],
        &["--threads", "1"],
        None,
    );

    // The marked copy: src_direction beside the source numbers, equal to the
    // record's direction on every row.
    let marked = read(&root.join("out-work/marked/GL_PR_CT_FGTO.parquet"));
    let names: Vec<&str> = marked.get_column_names().iter().map(|s| s.as_str()).collect();
    let at = names.iter().position(|n| *n == "src_observation_no").unwrap();
    assert_eq!(names[at + 1], "src_direction");
    let strs = |c: &str| -> Vec<String> {
        marked.column(c).unwrap().str().unwrap().into_iter().map(|v| v.unwrap().to_string()).collect()
    };
    assert_eq!(strs("src_direction"), strs("direction"));

    // The merge keeps 5048 and 5049 apart (the upcast markpres separated is a
    // profile of its own), and each row still says what its record was marked.
    let m = read(&merged);
    let joined = m
        .clone()
        .lazy()
        .filter(col("platform_code").eq(lit("FGTO")).and(col("profile_timestamp").cast(DataType::Int64).eq(lit(T0))))
        .group_by([col("src_profile_no"), col("src_direction")])
        .agg([len().alias("n")])
        .sort(["src_profile_no"], Default::default())
        .collect()
        .unwrap();
    let rows: Vec<(u32, String, u32)> = (0..joined.height())
        .map(|i| {
            (
                joined.column("src_profile_no").unwrap().u32().unwrap().get(i).unwrap(),
                joined.column("src_direction").unwrap().str().unwrap().get(i).unwrap().to_string(),
                joined.column("n").unwrap().u32().unwrap().get(i).unwrap(),
            )
        })
        .collect();
    assert_eq!(rows, [(5048, "D".to_string(), 396), (5049, "A".to_string(), 847)]);
    // Three casts and the NONE downcast; the two upcasts are profiles of their own.
    assert_eq!(m.column("profile_no").unwrap().u32().unwrap().n_unique().unwrap(), 5, "FGTO profiles");

    // The pressures decided, as in 0.38: the A upcast record is dropped, the
    // A-marked downcast is kept whole, the D full cast is trimmed.
    let df = read(&out);
    assert!(df.column("src_direction").is_err(), "droppres removes src_direction");
    let (p, _) = profile(&df, "FGTO", T0);
    assert_eq!(p.len(), 396);
    assert_eq!(profile(&df, "FGTO", T0 + 3_600_000).0.len(), 80);
    assert_eq!(profile(&df, "FGTO", T0 + 7_200_000).0.len(), 100);
    // The source mark stays on every kept row.
    let kept = marks_by_profile(&df.clone().lazy().filter(col("platform_code").eq(lit("FGTO"))).collect().unwrap());
    assert_eq!(kept.values().cloned().collect::<Vec<_>>(), [vec!["D".to_string()], vec!["A".to_string()], vec!["D".to_string()]]);

    // Measures: the mark beside class and outcome, for the records of groups
    // in which some record has levels after its deepest (the rule of 0.38).
    // The A downcast and the unmarked downcast have none, so are left out; the
    // direction tally below counts them.
    let ms = tsv_rows(&with(&mark_rep, ".measures.tsv"));
    let get = |pn: &str| ms.iter().find(|r| r["profile_no"] == pn).unwrap_or_else(|| panic!("{pn} missing"));
    let row = |pn: &str| (get(pn)["direction"].as_str(), get(pn)["class"].as_str(), get(pn)["outcome"].as_str());
    assert_eq!(row("5048"), ("D", "down", "kept_down"));
    assert_eq!(row("5049"), ("A", "up", "dropped"));
    assert_eq!(row("6001"), ("D", "full", "trimmed"));
    assert_eq!(ms.len(), 3, "6000, NONE and FILL have nothing after their deepest");
    let header = &read_tsv(&with(&mark_rep, ".measures.tsv"))[0];
    let o = header.iter().position(|c| c == "outcome").unwrap();
    assert_eq!(header[o + 1], "direction");

    // Every record by mark against its pressures, including those the
    // measures leave out (NONE, FILL): no variable and a fill cell apart.
    let dt: Vec<Vec<String>> = read_tsv(&with(&mark_rep, ".direction.tsv"));
    assert_eq!(dt[0], ["platform_code", "direction", "stored", "class", "n_records"]);
    let rows: Vec<String> = dt[1..].iter().map(|r| r.join(" ")).collect();
    assert_eq!(
        rows,
        [
            "FGTO A down down 1",
            "FGTO A up up 1",
            "FGTO D down down 1",
            "FGTO D down full 1",
            "FILL fill down down 1",
            "NONE none down down 1"
        ]
    );
    // Per file: whether it has the variable, and its records by mark.
    let df: Vec<String> = read_tsv(&with(&mark_rep, ".direction_files.tsv")).iter().map(|r| r.join(" ")).collect();
    assert_eq!(
        df,
        [
            "filename platform_code direction_variable n_records n_a n_d n_u n_fill n_none",
            "GL_PR_CT_FGTO FGTO yes 4 2 2 0 0 0",
            "GL_PR_CT_FILL FILL yes 1 0 0 0 1 0",
            "GL_PR_CT_NONE NONE no 1 0 0 0 0 1"
        ]
    );
    // The marked copy keeps null apart from the fill.
    let none = read(&root.join("out-work/marked/GL_PR_CT_NONE.parquet"));
    assert_eq!(none.column("src_direction").unwrap().null_count(), 50);
    let fill = read(&root.join("out-work/marked/GL_PR_CT_FILL.parquet"));
    assert_eq!(fill.column("src_direction").unwrap().str().unwrap().get(0), Some(""));

    // Order report: each listed record with its mark.
    let ord = tsv_rows(&with(&order_rep, ".profiles.tsv"));
    let r = ord.iter().find(|r| r["profile_no"] == "5049").unwrap();
    assert_eq!((r["kind"].as_str(), r["direction"].as_str()), ("reversed", "A"));
    let r = ord.iter().find(|r| r["profile_no"] == "6001").unwrap();
    assert_eq!((r["kind"].as_str(), r["direction"].as_str()), ("non_monotonic", "D"));
    assert_eq!(ord.len(), 2);
}

/// The recount reads the marks back and writes the same measures, byte for
/// byte, as markpres.
#[test]
fn recount_keeps_the_marks() {
    let (guard, src) = direction_sources();
    let prefix = guard.path().join("rep/test");
    run_markpres(&src, None, &["--threads", "1", "--upcast-report", prefix.to_str().unwrap()]);
    let again = guard.path().join("again/test");
    handle_dispatch(&args(&["upcast-recount", with(&prefix, ".measures.tsv").to_str().unwrap(), again.to_str().unwrap()]))
        .unwrap();
    for suf in [".summary.tsv", ".profiles.tsv", ".platforms.tsv", ".measures.tsv"] {
        assert_eq!(
            std::fs::read_to_string(with(&prefix, suf)).unwrap(),
            std::fs::read_to_string(with(&again, suf)).unwrap(),
            "{suf}"
        );
    }
}

/// A file marked by 0.38 has no `src_direction`; droppres still takes it.
#[test]
fn droppres_accepts_a_file_marked_without_src_direction() {
    let (guard, src) = direction_sources();
    let root = guard.path();
    let marked = root.join("marked");
    let merged = root.join("merged.parquet");
    run_markpres(&src, Some(&marked), &["--threads", "1"]);
    run_concat(&marked, &merged, &["--threads", "1"]);
    let mut df = read(&merged).drop("src_direction").unwrap();
    let old = root.join("old.parquet");
    ParquetWriter::new(std::fs::File::create(&old).unwrap()).finish(&mut df).unwrap();
    let out = root.join("out.parquet");
    run_droppres(&old, &out, None);
    let df = read(&out);
    assert_eq!(profile(&df, "FGTO", T0).0.len(), 396);
    assert!(df.column("is_upcast").is_err());
}

/// markpres refuses a file that already carries `src_direction`.
#[test]
fn markpres_refuses_a_file_with_src_direction() {
    let (guard, src) = direction_sources();
    let marked = guard.path().join("marked");
    run_markpres(&src, Some(&marked), &["--threads", "1"]);
    let mut df = read(&marked.join("GL_PR_CT_NONE.parquet")).select(["platform_code", "profile_no", "pres", "src_direction"]).unwrap();
    let again = guard.path().join("again");
    std::fs::create_dir_all(&again).unwrap();
    let f = again.join("x.parquet");
    ParquetWriter::new(std::fs::File::create(&f).unwrap()).finish(&mut df).unwrap();
    let err = handle_dispatch(&args(&["markpres", f.to_str().unwrap(), guard.path().join("y.parquet").to_str().unwrap()]))
        .unwrap_err()
        .to_string();
    assert!(err.contains("src_direction"), "{err}");
}

/// sqlite exports `direction` with the observations (a merged profile can hold
/// records marked differently).
#[test]
fn sqlite_exports_direction_per_observation() {
    let dir = tempfile::tempdir().unwrap();
    let pq = dir.path().join("mo.parquet");
    handle_dispatch(&args(&[
        "convert", "nrt_mo", "./tests/test_data/MO_PR_CT_SicilyChannel_2017.nc", pq.to_str().unwrap(),
    ]))
    .unwrap();
    let db = dir.path().join("mo.sqlite");
    handle_dispatch(&args(&["sqlite", pq.to_str().unwrap(), db.to_str().unwrap()])).unwrap();
    let conn = rusqlite::Connection::open(&db).unwrap();
    let (n, d): (i64, i64) = conn
        .query_row("SELECT COUNT(*), SUM(direction = 'D') FROM observation", [], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap();
    assert!(n > 0);
    assert_eq!(n, d);
}

// ── markpass: passes the marks do not describe ───────────────────────────────

/// `pass_severity` and `pass_reason`: every mixed profile is an error with how
/// the file marks it; a down or up profile is warned when its mark misleads.
#[test]
fn markpass_flags_passes_the_marks_do_not_describe() {
    let dir = tempfile::tempdir().unwrap();
    let src = dir.path().join("src");
    std::fs::create_dir_all(&src).unwrap();
    let h = 3_600_000;
    let twice = || {
        let mut p = ramp(2.0, 300.0, 80);
        p.extend(ramp(2.0, 300.0, 80));
        p
    };
    write_marked(
        &src,
        "GL_PR_CT_AAAA",
        "AAAA",
        &[
            (rec(1, T0, twice()), "D"),
            (rec(2, T0 + h, ramp(2.0, 300.0, 80)), "A"),
            (rec(3, T0 + 2 * h, ramp(300.0, 2.0, 80)), "U"),
            (rec(4, T0 + 3 * h, ramp(2.0, 300.0, 80)), "D"),
        ],
    );
    write_marked(&src, "GL_PR_CT_NONE", "NONE", &[(rec(1, T0, twice()), "-")]);
    write_marked(&src, "GL_PR_CT_FILL", "FILL", &[(rec(1, T0, ramp(300.0, 2.0, 80)), "")]);
    let marked = dir.path().join("marked");
    let merged = dir.path().join("merged.parquet");
    run_markpres(&src, Some(&marked), &["--threads", "1"]);
    run_concat(&marked, &merged, &["--threads", "1"]);
    let out = dir.path().join("out.parquet");
    let rep = dir.path().join("rep/test");
    dispatch(&["markpass", "--pass-report", rep.to_str().unwrap(), merged.to_str().unwrap(), out.to_str().unwrap()]);

    let df = read(&out);
    let names: Vec<&str> = df.get_column_names().iter().map(|s| s.as_str()).collect();
    let at = names.iter().position(|n| *n == "mixed_by").unwrap();
    assert_eq!(&names[at + 1..at + 3], ["pass_severity", "pass_reason"]);
    let marks = |p: &str, ts: i64| -> (String, String, String) {
        let one = df
            .clone()
            .lazy()
            .filter(col("platform_code").eq(lit(p)).and(col("profile_timestamp").cast(DataType::Int64).eq(lit(ts))))
            .select([col("cast_pass"), col("pass_severity"), col("pass_reason")])
            .unique(None, UniqueKeepStrategy::Any)
            .collect()
            .unwrap();
        assert_eq!(one.height(), 1, "{p} {ts}: the marks are constant within a profile");
        let s = |c: &str| one.column(c).unwrap().str().unwrap().get(0).unwrap().to_string();
        (s("cast_pass"), s("pass_severity"), s("pass_reason"))
    };
    let t = |a: &str, b: &str, c: &str| (a.to_string(), b.to_string(), c.to_string());
    assert_eq!(marks("AAAA", T0), t("mixed", "error", "one_mark"));
    assert_eq!(marks("AAAA", T0 + h), t("down", "warning", "against_order"));
    assert_eq!(marks("AAAA", T0 + 2 * h), t("up", "warning", "up_unmarked"));
    assert_eq!(marks("AAAA", T0 + 3 * h), t("down", "", ""));
    assert_eq!(marks("NONE", T0), t("mixed", "error", "no_variable"));
    assert_eq!(marks("FILL", T0), t("up", "warning", "up_unmarked"));

    // The reports: counts by severity and reason, and the profiles listed.
    let sum = tsv_rows(&with(&rep, ".summary.tsv"));
    let get = |k: &str| sum[0][k].clone();
    assert_eq!((get("n_error"), get("n_warning")), ("2".into(), "3".into()));
    assert_eq!((get("n_error_one_mark"), get("n_error_no_variable")), ("1".into(), "1".into()));
    assert_eq!((get("n_warning_against_order"), get("n_warning_up_unmarked")), ("1".into(), "2".into()));
    assert_eq!((get("platforms_error"), get("platforms_warning")), ("2".into(), "2".into()));
    let plats = tsv_rows(&with(&rep, ".platforms.tsv"));
    let aaaa = plats.iter().find(|r| r["platform_code"] == "AAAA").unwrap();
    assert_eq!((aaaa["n_error"].as_str(), aaaa["n_warning"].as_str()), ("1", "2"));
    let profs = tsv_rows(&with(&rep, ".profiles.tsv"));
    let listed: Vec<String> =
        profs.iter().map(|r| format!("{} {} {} {}", r["platform_code"], r["direction"], r["pass_severity"], r["pass_reason"])).collect();
    assert_eq!(
        listed,
        [
            "AAAA D error one_mark",
            "AAAA A warning against_order",
            "AAAA U warning up_unmarked",
            "FILL fill warning up_unmarked",
            "NONE none error no_variable"
        ]
    );
}
