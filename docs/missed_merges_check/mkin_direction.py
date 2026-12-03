import polars as pl, sys
# The 0.41 input with direction null where the source file has no DIRECTION variable.
for stem in sys.argv[1:]:
    allf = {l.strip() for l in open(f'hdr/{stem}.all') if l.strip()}
    withf = {l.strip() for l in open(f'hdr/{stem}.with') if l.strip()}
    lf = pl.scan_parquet(f'in/{stem}.parquet')
    if not withf:
        lf = lf.with_columns(pl.lit(None, dtype=pl.String).alias('direction'))
    else:
        cond = pl.lit(False)
        for f in sorted(allf - withf):
            cond = cond | (pl.col('filename') == f)
        lf = lf.with_columns(pl.when(cond).then(pl.lit(None, dtype=pl.String)).otherwise(pl.col('direction')).alias('direction'))
    lf.sink_parquet(f'in2/{stem}.parquet', row_group_size=100_000)
    print(stem, flush=True)
