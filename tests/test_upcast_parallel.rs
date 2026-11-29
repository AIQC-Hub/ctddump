//! markpres, concat convert and droppres across parallel workers. Its own binary
//! because it sets `CTDDUMP_CHUNK_ROWS`, which is process-global.

mod upcast_fixtures;

use upcast_fixtures::*;

#[test]
fn test_upcast_parallel_matches_sequential() {
    let (dir, src) = fixtures();
    let seq = dir.path().join("seq.parquet");
    let par = dir.path().join("par.parquet");
    let (ms, mp) = (dir.path().join("ms"), dir.path().join("mp"));
    let (rs, rp) = (dir.path().join("rs"), dir.path().join("rp"));
    let ms_s = ms.to_str().unwrap().to_string();
    let mp_s = mp.to_str().unwrap().to_string();
    let merged_s = run_pipeline(&src, &seq, &["--threads", "1", "--upcast-report", &ms_s], &["--threads", "1"], Some(&rs));
    // Tiny chunks: one range per platform, merged in parallel, and every file
    // marked and every droppres pass read in many windows.
    std::env::set_var("CTDDUMP_CHUNK_ROWS", "10");
    let merged_p = run_pipeline(&src, &par, &["--threads", "4", "--upcast-report", &mp_s], &["--threads", "4"], Some(&rp));
    std::env::remove_var("CTDDUMP_CHUNK_ROWS");
    assert!(read(&merged_s).equals_missing(&read(&merged_p)));
    assert!(read(&seq).equals_missing(&read(&par)));
    for (a, b) in [(&ms, &mp), (&rs, &rp)] {
        for ext in ["summary", "profiles", "platforms"] {
            let x = std::fs::read_to_string(format!("{}.{ext}.tsv", a.display())).unwrap();
            let y = std::fs::read_to_string(format!("{}.{ext}.tsv", b.display())).unwrap();
            assert_eq!(x, y, "{ext}");
        }
    }
}
