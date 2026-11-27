//! The upcast reports end to end: `concat convert --upcast-report` on synthetic
//! casts, then the "Full casts" section of `report summary` and the cross-product
//! page of `report upcast`.

mod upcast_fixtures;

use std::fs;
use std::path::Path;

use ctddump::handle_dispatch;
use upcast_fixtures::*;

fn dispatch(args: &[&str]) {
    let v: Vec<String> = args.iter().map(|s| s.to_string()).collect();
    handle_dispatch(&v).unwrap();
}

/// Merge the fixtures into two products (all files, and the split cast alone)
/// and write their upcast reports, plus a two-setting sweep for the first.
fn report_tree(root: &Path) -> std::path::PathBuf {
    let (_g, src) = fixtures();
    let rep = root.join("report");
    let up = rep.join("convert/upcast");
    let out = root.join("out.parquet");
    let s = |p: &Path| p.to_str().unwrap().to_string();
    run_concat(&src, &out, &["--threads", "1", "--upcast-report", &s(&up.join("nrt_mo_gl"))]);
    run_concat(
        &src,
        &out,
        &["--threads", "1", "--pattern", "GL_PR_CT_SPLT*", "--upcast-report", &s(&up.join("cora_mo"))],
    );
    for (l, r) in [("3", "0.5"), ("5", "0.5"), ("5", "0.99")] {
        let pre = up.join(format!("sweep/L{l}_R{r}/nrt_mo_gl"));
        run_concat(
            &src,
            &out,
            &["--threads", "1", "--min-upcast-levels", l, "--min-upcast-rise", r, "--upcast-report", &s(&pre)],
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
    rep
}

#[test]
fn summary_page_breaks_full_casts_down_by_case() {
    let dir = tempfile::tempdir().unwrap();
    let rep = report_tree(dir.path());
    let dest = dir.path().join("s.md");
    dispatch(&[
        "report", "summary", "nrt_mo_gl",
        "--report-dir", rep.to_str().unwrap(),
        "--out-dir", dir.path().join("output").to_str().unwrap(),
        "-o", dest.to_str().unwrap(),
    ]);
    let md = fs::read_to_string(&dest).unwrap();
    assert!(md.contains("## Full casts"), "{md}");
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
    assert!(md.contains("upcast/nrt_mo_gl.profiles.tsv"), "{md}");
}

#[test]
fn upcast_page_collects_products_sweep_and_checks() {
    let dir = tempfile::tempdir().unwrap();
    let rep = report_tree(dir.path());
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
    assert!(md.contains("at least 5 levels per pass, rising at least 0.5"), "{md}");
    assert!(md.contains("| Mediterranean GL | dropped | 1 | 2 | 2 | 2 | 1,114 | 4 | 4 |"), "{md}");
    assert!(md.contains("| Mediterranean CORA | dropped | 0 | 2 | 0 | 2 | 967 | 1 | 1 |"), "{md}");
    assert!(md.contains("| All products |  | 1 | 4 | 2 | 4 | 2,081 |  |  |"), "{md}");
    assert!(!md.contains("Baltic GL"), "{md}");

    // Sweep: settings sorted, default marked; at rise 0.99 the full cast is not found.
    assert!(md.contains("## Settings"), "{md}");
    assert!(md.contains("**Mediterranean GL**"), "{md}");
    let l3 = md.find("| 3 | 0.5 |").unwrap();
    let l5 = md.find("| 5 (default) | 0.5 | 1 | 2 | 2 | 2 | 1,114 |").unwrap();
    let l5x = md.find("| 5 | 0.99 | 0 | 2 |").unwrap();
    assert!(l3 < l5 && l5 < l5x, "{md}");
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
