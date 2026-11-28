//! `concat upcast-recount`: the reports it derives from one merge's measures TSV
//! must be the same, byte for byte, as a full merge at each setting writes.

mod upcast_fixtures;

use std::fs;
use std::path::{Path, PathBuf};

use ctddump::handle_dispatch;
use upcast_fixtures::*;

const SUFFIXES: [&str; 4] = [".summary.tsv", ".profiles.tsv", ".platforms.tsv", ".measures.tsv"];

fn with(prefix: &Path, suffix: &str) -> PathBuf {
    PathBuf::from(format!("{}{}", prefix.display(), suffix))
}

/// The shared fixtures plus two groups that test what the recount relies on:
/// a group whose down record (no level after its deepest) only finds an up
/// partner at a looser setting, and a full cast with missing pressures.
fn sources() -> (tempfile::TempDir, PathBuf) {
    let (guard, src) = fixtures();
    // 5 -> 200 -> 20 in 6 levels is neither at the defaults, up at 3 levels,
    // and then pairs with the clean downcast 462 as a split cast.
    write_file(
        &src,
        "MO_PR_CT_PAIR",
        "PAIR",
        &[rec(461, T0, vec![5.0, 70.0, 200.0, 120.0, 60.0, 20.0]), rec(462, T0, ramp(3.0, 190.0, 40))],
    );
    // A full cast with missing pressures before and after its deepest level.
    let mut nans = ramp(2.0, 150.0, 60);
    nans[10] = f32::NAN;
    nans.extend(ramp(145.0, 8.0, 30));
    nans[70] = f32::NAN;
    nans.push(f32::NAN);
    write_file(&src, "GL_PR_CT_NANS", "NANS", &[rec(900, T0, nans)]);
    (guard, src)
}

fn recount(measures: &Path, prefix: &Path, l: &str, r: &str, d: &str) {
    let args: Vec<String> = [
        "concat", "upcast-recount",
        measures.to_str().unwrap(), prefix.to_str().unwrap(),
        "--min-upcast-levels", l, "--min-upcast-rise", r, "--min-upcast-dbar", d,
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    handle_dispatch(&args).unwrap();
}

fn check_matches_full_merge(extra: &[&str]) {
    let (guard, src) = sources();
    let root = guard.path();
    let out = root.join("out.parquet");
    let s = |p: &Path| p.to_str().unwrap().to_string();

    let base = root.join("default/merge");
    let mut args = vec!["--threads", "1"];
    args.extend_from_slice(extra);
    let base_s = s(&base);
    let mut a = args.clone();
    a.extend_from_slice(&["--upcast-report", &base_s]);
    run_concat(&src, &out, &a);
    let measures = with(&base, ".measures.tsv");

    let settings = [
        ("5", "0.5", "5"), ("3", "0.5", "5"), ("10", "0.5", "5"), ("5", "0.3", "5"),
        ("5", "0.8", "5"), ("5", "0.5", "2"), ("5", "0.5", "10"), ("2", "0.1", "0"), ("0", "0", "0"),
    ];
    for (l, r, d) in settings {
        let full = root.join(format!("full/L{l}_R{r}_D{d}"));
        let fast = root.join(format!("fast/L{l}_R{r}_D{d}"));
        let full_s = s(&full);
        let mut a = args.clone();
        a.extend_from_slice(&[
            "--min-upcast-levels", l, "--min-upcast-rise", r, "--min-upcast-dbar", d, "--upcast-report", &full_s,
        ]);
        run_concat(&src, &out, &a);
        recount(&measures, &fast, l, r, d);
        for suf in SUFFIXES {
            let (x, y) = (fs::read_to_string(with(&full, suf)).unwrap(), fs::read_to_string(with(&fast, suf)).unwrap());
            assert_eq!(x, y, "{suf} differs at levels {l}, rise {r}, floor {d} ({extra:?})");
        }
    }
}

#[test]
fn recount_matches_full_merge() {
    check_matches_full_merge(&[]);
}

#[test]
fn recount_matches_full_merge_with_missing_pressures_kept() {
    check_matches_full_merge(&["--keep-na-pres"]);
}

#[test]
fn measures_hold_every_record_of_a_group_that_could_be_handled() {
    let (guard, src) = sources();
    let root = guard.path();
    let base = root.join("merge");
    run_concat(&src, &root.join("out.parquet"), &["--threads", "1", "--upcast-report", base.to_str().unwrap()]);
    let rows = read_tsv(&with(&base, ".measures.tsv"));
    let h = &rows[0];
    let col = |n: &str| h.iter().position(|c| c == n).unwrap();
    let find = |pn: &str| rows.iter().find(|r| r[col("platform_code")] == "PAIR" && r[col("profile_no")] == pn).cloned();
    // 462 has no level after its deepest, but its group mate 461 has.
    let r462 = find("462").expect("462 listed");
    assert_eq!(r462[col("n_after")], "0");
    assert_eq!(r462[col("pres_min_after")], "");
    assert_eq!(r462[col("outcome")], "sorted");
    let r461 = find("461").expect("461 listed");
    assert_eq!((r461[col("pres_min_before")].as_str(), r461[col("pres_min_after")].as_str()), ("5", "20"));
    assert_eq!(r461[col("class")], "neither");

    // At 3 levels the pair is a split cast: 461 dropped, 462 kept.
    let fast = root.join("L3");
    recount(&with(&base, ".measures.tsv"), &fast, "3", "0.5", "5");
    let prof = fs::read_to_string(with(&fast, ".profiles.tsv")).unwrap();
    assert!(prof.lines().any(|l| l.starts_with("MO_PR_CT_PAIR\tPAIR\t461,462\t461\t") && l.contains("\tsplit_records\t40\t6\t")), "{prof}");
}

#[test]
fn recount_rejects_measures_from_an_older_version() {
    let dir = tempfile::tempdir().unwrap();
    let old = dir.path().join("old.measures.tsv");
    fs::write(
        &old,
        "filename\tplatform_code\tprofile_no\tprofile_timestamp\tlongitude\tlatitude\tn_obs\tn_pres\t\
         pres_first\tpres_last\tpres_min\tpres_max\tdeepest_index\tn_after\tdescent_dbar\tdescent_share\t\
         rise_dbar\trise_share\tclass\toutcome\n",
    )
    .unwrap();
    let args: Vec<String> = ["concat", "upcast-recount", old.to_str().unwrap(), dir.path().join("x").to_str().unwrap()]
        .iter()
        .map(|s| s.to_string())
        .collect();
    let err = handle_dispatch(&args).unwrap_err().to_string();
    assert!(err.contains("pres_min_before") && err.contains("older ctddump"), "{err}");
}
