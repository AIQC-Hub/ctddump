//! `concat convert --upcast` across parallel platform ranges. Its own binary
//! because it sets `CTDDUMP_CHUNK_ROWS`, which is process-global.

mod upcast_fixtures;

use upcast_fixtures::*;

#[test]
fn test_upcast_parallel_matches_sequential() {
    let (dir, src) = fixtures();
    let seq = dir.path().join("seq.parquet");
    let par = dir.path().join("par.parquet");
    let (rs, rp) = (dir.path().join("rs"), dir.path().join("rp"));
    run_concat(&src, &seq, &["--threads", "1", "--upcast-report", rs.to_str().unwrap()]);
    // Tiny chunks force one range per platform, processed in parallel.
    std::env::set_var("CTDDUMP_CHUNK_ROWS", "10");
    run_concat(&src, &par, &["--threads", "4", "--upcast-report", rp.to_str().unwrap()]);
    std::env::remove_var("CTDDUMP_CHUNK_ROWS");
    assert!(read(&seq).equals_missing(&read(&par)));
    for ext in ["summary", "profiles", "platforms"] {
        let a = std::fs::read_to_string(format!("{}.{ext}.tsv", rs.display())).unwrap();
        let b = std::fs::read_to_string(format!("{}.{ext}.tsv", rp.display())).unwrap();
        assert_eq!(a, b, "{ext}");
    }
}

