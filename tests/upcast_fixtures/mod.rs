//! Shared synthetic fixtures for the upcast tests (`markpres`, `droppres`).
#![allow(dead_code)]

use std::path::{Path, PathBuf};

use ctddump::handle_dispatch;
use polars::prelude::*;

/// One source record: `profile_no`, timestamp (ms), lon, lat, stored pressures.
pub struct Rec {
    pub profile_no: u32,
    pub ts_ms: i64,
    pub lon: f32,
    pub lat: f32,
    pub pres: Vec<f32>,
}

pub fn rec(profile_no: u32, ts_ms: i64, pres: Vec<f32>) -> Rec {
    Rec { profile_no, ts_ms, lon: 7.30437, lat: 43.63913, pres }
}

pub fn ramp(a: f32, b: f32, n: usize) -> Vec<f32> {
    (0..n).map(|i| a + (b - a) * i as f32 / (n - 1) as f32).collect()
}

/// Write one per-file Parquet as `batch convert` would: rows in stored order,
/// `temp` = `profile_no * 1000 + observation_no` so each row can be traced.
pub fn write_file(dir: &Path, stem: &str, platform: &str, recs: &[Rec]) {
    let (mut pc, mut pn, mut ts, mut obs, mut lon, mut lat, mut fname, mut pres, mut temp) =
        (vec![], vec![], vec![], vec![], vec![], vec![], vec![], vec![], vec![]);
    for r in recs {
        for (i, &p) in r.pres.iter().enumerate() {
            pc.push(platform.to_string());
            pn.push(r.profile_no);
            ts.push(r.ts_ms);
            obs.push(i as u32 + 1);
            lon.push(r.lon);
            lat.push(r.lat);
            fname.push(stem.to_string());
            pres.push(p);
            temp.push((r.profile_no * 1000 + i as u32 + 1) as f32);
        }
    }
    let ts = Series::new("profile_timestamp".into(), ts)
        .cast(&DataType::Datetime(TimeUnit::Milliseconds, None))
        .unwrap();
    let mut df = DataFrame::new(vec![
        Series::new("platform_code".into(), pc),
        Series::new("profile_no".into(), pn),
        ts,
        Series::new("observation_no".into(), obs),
        Series::new("longitude".into(), lon),
        Series::new("latitude".into(), lat),
        Series::new("filename".into(), fname),
        Series::new("temp".into(), temp),
        Series::new("pres".into(), pres),
    ])
    .unwrap();
    let f = std::fs::File::create(dir.join(format!("{stem}.parquet"))).unwrap();
    ParquetWriter::new(f).finish(&mut df).unwrap();
}

pub fn run_concat(src: &Path, out: &Path, extra: &[&str]) {
    let mut args: Vec<String> = vec!["concat".into(), "convert".into()];
    args.extend(extra.iter().map(|s| s.to_string()));
    args.push(src.to_str().unwrap().into());
    args.push(out.to_str().unwrap().into());
    handle_dispatch(&args).unwrap();
}

pub fn dispatch(args: &[&str]) {
    let v: Vec<String> = args.iter().map(|s| s.to_string()).collect();
    handle_dispatch(&v).unwrap();
}

/// `markpres [extra] <src> [dest]`.
pub fn run_markpres(src: &Path, dest: Option<&Path>, extra: &[&str]) {
    let mut args: Vec<String> = vec!["markpres".into()];
    args.extend(extra.iter().map(|s| s.to_string()));
    args.push(src.to_str().unwrap().into());
    if let Some(d) = dest {
        args.push(d.to_str().unwrap().into());
    }
    handle_dispatch(&args).unwrap();
}

/// `droppres [--report <report>] <src> <dest>`.
pub fn run_droppres(src: &Path, dest: &Path, report: Option<&Path>) {
    let mut args: Vec<String> = vec!["droppres".into()];
    if let Some(r) = report {
        args.push("--report".into());
        args.push(r.to_str().unwrap().into());
    }
    args.push(src.to_str().unwrap().into());
    args.push(dest.to_str().unwrap().into());
    handle_dispatch(&args).unwrap();
}

/// markpres, concat convert, droppres: the marked copies and the merge go to a
/// work directory beside `out`. Returns the merged (still marked) file.
pub fn run_pipeline(src: &Path, out: &Path, mark: &[&str], concat: &[&str], report: Option<&Path>) -> PathBuf {
    let stem = out.file_stem().unwrap().to_str().unwrap();
    let work = out.with_file_name(format!("{stem}-work"));
    let marked = work.join("marked");
    let merged = work.join("merged.parquet");
    let _ = std::fs::remove_dir_all(&work);
    run_markpres(src, Some(&marked), mark);
    run_concat(&marked, &merged, concat);
    run_droppres(&merged, out, report);
    merged
}

pub fn read(path: &Path) -> DataFrame {
    ParquetReader::new(std::fs::File::open(path).unwrap()).finish().unwrap()
}

/// `(platform, ts_ms)` -> pressures and temps of that output profile, in order.
pub fn profile(df: &DataFrame, platform: &str, ts_ms: i64) -> (Vec<f32>, Vec<f32>) {
    let out = df
        .clone()
        .lazy()
        .filter(
            col("platform_code")
                .eq(lit(platform))
                .and(col("profile_timestamp").cast(DataType::Int64).eq(lit(ts_ms))),
        )
        .collect()
        .unwrap();
    let p = out.column("pres").unwrap().f32().unwrap().into_no_null_iter().collect();
    let t = out.column("temp").unwrap().f32().unwrap().into_no_null_iter().collect();
    (p, t)
}

pub const T0: i64 = 1_446_195_436_000; // 2015-10-30 08:57:16

/// Build the six cases in one source directory. Returns (tempdir, src path).
pub fn fixtures() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let src = dir.path().join("src");
    std::fs::create_dir_all(&src).unwrap();

    // Split cast: down record 5048 (396 levels), up record 5049 (847 levels).
    // A second, later cast stored the same way.
    write_file(
        &src,
        "GL_PR_CT_SPLT",
        "SPLT",
        &[
            rec(5048, T0, ramp(5.5, 330.9, 396)),
            rec(5049, T0, ramp(330.9, 4.3, 847)),
            rec(5050, T0 + 3_600_000, ramp(3.0, 200.0, 100)),
            rec(5051, T0 + 3_600_000, ramp(200.0, 3.0, 120)),
        ],
    );

    // Full cast in one record: 2.09 down to 277.36 (300 levels, small steps),
    // back up to 9.98 (147 levels).
    let mut full = ramp(2.09, 277.36, 300);
    for i in (10..290).step_by(25) {
        full[i] = full[i - 2];
    }
    full.extend(ramp(275.0, 9.98, 147));
    write_file(&src, "GL_PR_CT_FULL", "FULL", &[rec(3469, T0, full)]);

    // Heave steps: a downcast that steps back by up to 1 dbar here and there,
    // and at its last level.
    let mut heave = ramp(1.0, 500.0, 1000);
    for i in (50..990).step_by(37) {
        heave[i] -= 1.0;
    }
    heave.push(499.0);
    write_file(&src, "GL_PR_CT_HEAV", "HEAV", &[rec(4639, T0, heave)]);

    // One stray level: 1.4 to 52.7 dbar, then one level at 1 dbar.
    let mut stray = ramp(1.4, 52.7, 60);
    stray.push(1.0);
    write_file(&src, "BO_PR_CT_STRY", "STRY", &[rec(106, T0, stray)]);

    // A record stored bottom up, no downcast.
    write_file(&src, "GL_PR_CT_BTUP", "BTUP", &[rec(3881, T0, ramp(800.0, 2.0, 400))]);

    // A group with up records only: two up records of one time and position.
    write_file(
        &src,
        "GL_PR_CT_UPON",
        "UPON",
        &[rec(10, T0, ramp(150.0, 80.0, 30)), rec(11, T0, ramp(80.0, 4.0, 40))],
    );
    // A shallow Baltic record that steps back from ship heave: 1 to 4 dbar and
    // back to 1.5. The 5 dbar floor keeps it from counting as a full cast.
    let mut shallow = ramp(1.0, 4.0, 20);
    shallow.extend(ramp(3.8, 1.5, 10));
    write_file(&src, "BO_PR_CT_SHAL", "SHAL", &[rec(77, T0, shallow)]);
    (dir, src)
}

pub fn is_sorted(p: &[f32]) -> bool {
    p.windows(2).all(|w| w[0] <= w[1])
}

pub fn read_tsv(path: &Path) -> Vec<Vec<String>> {
    std::fs::read_to_string(path)
        .unwrap()
        .lines()
        .map(|l| l.split('\t').map(String::from).collect())
        .collect()
}

