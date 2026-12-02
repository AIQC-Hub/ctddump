//! The upcast reports end to end: markpres, concat convert and droppres on
//! synthetic casts, then the "Mark passes" stage of `report summary` and the
//! cross-product page of `report upcast`.

mod upcast_fixtures;

use std::fs;
use std::path::Path;

use upcast_fixtures::*;

/// Run two products through markpres, concat and droppres (all files, and the
/// split cast alone) and write their upcast reports, plus a sweep for the first.
/// Returns the report root, and the fixtures' guard and per-file Parquet dir.
fn report_tree(root: &Path) -> (std::path::PathBuf, tempfile::TempDir, std::path::PathBuf) {
    let (guard, src) = fixtures();
    let rep = root.join("report");
    let up = rep.join("convert/upcast");
    let dp = rep.join("clean/droppres");
    let s = |p: &Path| p.to_str().unwrap().to_string();
    run_pipeline(
        &src,
        &root.join("nrt_mo_gl.parquet"),
        &["--threads", "1", "--upcast-report", &s(&up.join("nrt_mo_gl"))],
        &["--threads", "1"],
        Some(&dp.join("nrt_mo_gl")),
    );
    run_pipeline(
        &src,
        &root.join("cora_mo.parquet"),
        &["--threads", "1", "--pattern", "GL_PR_CT_SPLT*", "--upcast-report", &s(&up.join("cora_mo"))],
        &["--threads", "1"],
        Some(&dp.join("cora_mo")),
    );
    for (l, r, d) in [("5", "0.5", "5"), ("3", "0.5", "5"), ("5", "0.99", "5"), ("5", "0.5", "2")] {
        let pre = up.join(format!("sweep/L{l}_R{r}_D{d}/nrt_mo_gl"));
        run_markpres(
            &src,
            None,
            &[
                "--threads", "1", "--min-upcast-levels", l, "--min-upcast-rise", r, "--min-upcast-dbar", d,
                "--upcast-report", &s(&pre),
            ],
        );
    }
    fs::write(
        up.join("check.tsv"),
        "filename\tprofile_no\tstem\texpected\n\
         GL_PR_CT_SPLT\t5048\tnrt_mo_gl\tkeep 5048\n\
         GL_PR_CT_SPLT\t5049\tnrt_mo_gl\tdrop 5049\n\
         GL_PR_CT_FULL\t3469\t\tone record\n\
         BO_PR_CT_STRY\t106\tnrt_mo_gl\tsorted\n\
         GL_PR_CT_BTUP\t3881\tnrt_mo_gl\tsorted\n",
    )
    .unwrap();
    (rep, guard, src)
}

#[test]
fn summary_page_breaks_full_casts_down_by_case() {
    let dir = tempfile::tempdir().unwrap();
    let (rep, _g, _) = report_tree(dir.path());
    let dest = dir.path().join("s.md");
    dispatch(&[
        "report", "summary", "nrt_mo_gl",
        "--report-dir", rep.to_str().unwrap(),
        "--out-dir", dir.path().join("output").to_str().unwrap(),
        "-o", dest.to_str().unwrap(),
    ]);
    let md = fs::read_to_string(&dest).unwrap();
    assert!(md.contains("## Mark passes"), "{md}");
    assert!(md.find("## Mark passes").unwrap() > md.find("# Cleaning").unwrap(), "{md}");
    assert!(md.contains("**By case**"), "{md}");
    // Two split casts: 4 records, 2 dropped; kept 396 + 100, dropped 847 + 120.
    assert!(md.contains("| Split over records | 2 | 4 | 2 | 496 | 967 |"), "{md}");
    assert!(md.contains("| Full cast in one record | 1 | 1 | 0 | 300 | 147 |"), "{md}");
    assert!(md.contains("| Upcast records only | 2 | 3 | 0 | 470 | 0 |"), "{md}");
    // Largest first; up-only casts (nothing dropped) are not listed.
    assert!(md.contains("**Largest casts**"), "{md}");
    assert!(
        md.contains("| GL_PR_CT_SPLT | 5048, 5049 | 5049 | 2015-10-30 08:57:16 | split records | 396 | 847 | 5.5 to 330.9 |"),
        "{md}"
    );
    assert!(md.find("| GL_PR_CT_SPLT | 5048").unwrap() < md.find("| GL_PR_CT_FULL |").unwrap(), "{md}");
    assert!(!md.contains("| GL_PR_CT_UPON |"), "{md}");
    assert!(md.contains("clean/droppres/nrt_mo_gl.profiles.tsv"), "{md}");
    assert!(md.contains("| Minimum rise (dbar) | 5 |"), "{md}");
}

#[test]
fn upcast_page_collects_products_sweep_and_checks() {
    let dir = tempfile::tempdir().unwrap();
    let (rep, _g, _) = report_tree(dir.path());
    let dest = dir.path().join("upcast.md");
    dispatch(&[
        "report", "upcast",
        "--report-dir", rep.to_str().unwrap(),
        "-o", dest.to_str().unwrap(),
        "nrt_mo_gl=Mediterranean GL",
        "cora_mo=Mediterranean CORA",
        "nrt_bo_gl=Baltic GL", // no reports: left out
    ]);
    let md = fs::read_to_string(&dest).unwrap();
    assert!(md.starts_with("# Full casts\n"), "{md}");

    // By product, with a total row (platforms and files not summed).
    assert!(md.contains("## By product"), "{md}");
    assert!(md.contains("at least 5 levels per pass, rising at least 0.5 of the record's pressure range and at least 5 dbar"), "{md}");
    assert!(md.contains("| Mediterranean GL | dropped | 1 | 2 | 2 | 0 | 2 | 1,114 | 4 | 4 |"), "{md}");
    assert!(md.contains("| Mediterranean CORA | dropped | 0 | 2 | 0 | 0 | 2 | 967 | 1 | 1 |"), "{md}");
    assert!(md.contains("| All products |  | 1 | 4 | 2 | 0 | 4 | 2,081 |  |  |"), "{md}");
    assert!(!md.contains("Baltic GL"), "{md}");

    // Direction marks: the synthetic files have no marks, so all 11 records are
    // "none" (no variable); one row per product, no total row (products can share files).
    let marks = md.find("## Direction marks").expect("direction section");
    assert!(md.find("## By product").unwrap() < marks && marks < md.find("## Settings").unwrap(), "{md}");
    assert!(md.contains("| Mediterranean GL | 11 | 0 | 0 | 0 | 0 | 11 | 0 |  | 0 |  |"), "{md}");
    assert!(md.contains("| Mediterranean CORA | 4 | 0 | 0 | 0 | 0 | 4 | 0 |  | 0 |  |"), "{md}");
    assert_eq!(md.matches("All products").count(), 1, "only By product has a total row\n{md}");

    // Sweep: default first, then one change at a time; at rise 0.99 the full cast
    // is not found, at a 2 dbar floor the shallow heave record is.
    assert!(md.contains("## Settings"), "{md}");
    assert!(md.contains("**Mediterranean GL**"), "{md}");
    let d = md.find("| default | 5 | 0.5 | 5 | 1 | 2 | 2 | 0 | 2 | 1,114 |").expect("default row");
    let l3 = md.find("| levels | 3 | 0.5 | 5 |").unwrap();
    let r = md.find("| rise | 5 | 0.99 | 5 | 0 | 2 |").unwrap();
    let f = md.find("| floor | 5 | 0.5 | 2 | 2 | 2 |").unwrap();
    assert!(d < l3 && l3 < r && r < f, "{md}");
    assert!(md.contains("Split casts range from 2 to 2 over these settings, 0.0% around the default 2."), "{md}");
    assert!(!md.contains("**Mediterranean CORA**"), "no sweep for cora_mo\n{md}");

    // Casts to check.
    assert!(md.contains("## Casts to check"), "{md}");
    assert!(
        md.contains("| GL_PR_CT_SPLT | 5048 | keep 5048 | Mediterranean GL | split cast: this record kept, 5049 dropped | 396 | 847 | 5.5 to 330.9 |"),
        "{md}"
    );
    assert!(md.contains("| GL_PR_CT_SPLT | 5049 | drop 5049 | Mediterranean GL | split cast: this record dropped (records 5048, 5049) |"), "{md}");
    assert!(md.contains("| GL_PR_CT_FULL | 3469 | one record | Mediterranean GL | full cast in one record: upcast dropped | 300 | 147 |"), "{md}");
    assert!(md.contains("| BO_PR_CT_STRY | 106 | sorted | Mediterranean GL | not handled: sorted as before |"), "{md}");
    assert!(md.contains("| GL_PR_CT_BTUP | 3881 | sorted | Mediterranean GL | upcast records only: kept and sorted | 400 | 0 |"), "{md}");
    assert!(!md.contains('\u{2014}'), "em dash in output");

    // HTML renders too.
    let html = dir.path().join("upcast.html");
    dispatch(&[
        "report", "upcast", "--format", "html",
        "--report-dir", rep.to_str().unwrap(),
        "-o", html.to_str().unwrap(),
        "nrt_mo_gl",
    ]);
    let h = fs::read_to_string(&html).unwrap();
    assert!(h.contains("<h2>By product</h2>") || h.contains("By product"), "{h}");
}

#[test]
fn upcast_page_without_reports_has_no_sections() {
    let dir = tempfile::tempdir().unwrap();
    let dest = dir.path().join("upcast.md");
    dispatch(&[
        "report", "upcast",
        "--report-dir", dir.path().to_str().unwrap(),
        "-o", dest.to_str().unwrap(),
        "nrt_mo_gl",
    ]);
    let md = fs::read_to_string(&dest).unwrap();
    assert!(md.contains("_No section source files were found._"), "{md}");
}

#[test]
fn upcast_plots_page_shows_records_that_change() {
    let dir = tempfile::tempdir().unwrap();
    let (rep, _g, src) = report_tree(dir.path());
    let dest = dir.path().join("plots.md");
    let product = format!("nrt_mo_gl={}=Mediterranean GL", src.display());
    dispatch(&[
        "report", "upcast-plots",
        "--report-dir", rep.to_str().unwrap(),
        "-o", dest.to_str().unwrap(),
        &product,
    ]);
    let md = fs::read_to_string(&dest).unwrap();
    assert!(md.starts_with("# Full casts: records that change\n"), "{md}");
    // At rise 0.99 the full cast is sorted; at a 2 dbar floor the shallow record
    // is trimmed; levels 3 changes nothing here.
    assert!(md.contains("| Rise 0.99 | Mediterranean GL | 1 | trimmed to sorted: 1 |"), "{md}");
    assert!(md.contains("| Floor 2 dbar | Mediterranean GL | 1 | sorted to trimmed: 1 |"), "{md}");
    assert!(md.contains("| Levels 3 | Mediterranean GL | 0 |  |"), "{md}");
    assert!(md.contains("### Rise 0.99 against the default"), "{md}");
    assert!(md.contains("<b>GL_PR_CT_FULL</b> record 3469 (FULL)"), "{md}");
    assert!(md.contains("default: trimmed; rise 0.99: sorted"), "{md}");
    assert!(md.contains("<b>BO_PR_CT_SHAL</b> record 77 (SHAL)"), "{md}");
    assert!(md.contains("2015-10-30 08:57:16, 7.30437, 43.63913; Mediterranean GL"), "{md}");
    // One SVG per plotted record, with dropped levels in red (147 for FULL).
    assert_eq!(md.matches("<svg").count(), 2, "{md}");
    assert!(md.matches("fill=\"#d0453a\"").count() >= 147 + 10, "{md}");
    assert!(!md.contains("Per-file Parquet not found"), "{md}");
    assert!(!md.contains('\u{2014}'), "em dash in output");
}

#[test]
fn upcast_plots_page_without_sweep_says_so() {
    let dir = tempfile::tempdir().unwrap();
    let dest = dir.path().join("plots.md");
    dispatch(&[
        "report", "upcast-plots",
        "--report-dir", dir.path().to_str().unwrap(),
        "-o", dest.to_str().unwrap(),
        "nrt_mo_gl=nowhere",
    ]);
    let md = fs::read_to_string(&dest).unwrap();
    assert!(md.contains("No settings sweep was found"), "{md}");
}

#[test]
fn check_table_says_when_a_kept_split_record_was_trimmed() {
    let dir = tempfile::tempdir().unwrap();
    let (rep, _g, _) = report_tree(dir.path());
    // Make record 5048, the kept downcast of the split cast, a trimmed one in
    // the measures, as FKJB 3469 is in the real data.
    let m = rep.join("convert/upcast/nrt_mo_gl.measures.tsv");
    let text = fs::read_to_string(&m).unwrap();
    let mut lines = text.lines();
    let header: Vec<&str> = lines.next().unwrap().split('\t').collect();
    let col = |n: &str| header.iter().position(|h| *h == n).unwrap();
    let (fi, pi, oi) = (col("filename"), col("profile_no"), col("outcome"));
    let mut out = vec![header.join("\t")];
    let mut hit = false;
    for l in lines {
        let mut f: Vec<String> = l.split('\t').map(str::to_string).collect();
        if f[fi] == "GL_PR_CT_SPLT" && f[pi] == "5048" {
            assert_eq!(f[oi], "kept_down");
            f[oi] = "trimmed".into();
            hit = true;
        }
        out.push(f.join("\t"));
    }
    assert!(hit);
    fs::write(&m, out.join("\n") + "\n").unwrap();

    let dest = dir.path().join("upcast.md");
    dispatch(&["report", "upcast", "--report-dir", rep.to_str().unwrap(), "-o", dest.to_str().unwrap(), "nrt_mo_gl"]);
    let md = fs::read_to_string(&dest).unwrap();
    assert!(md.contains("| GL_PR_CT_SPLT | 5048 | keep 5048 | nrt_mo_gl | split cast: this record trimmed to its downcast, 5049 dropped |"), "{md}");
}
