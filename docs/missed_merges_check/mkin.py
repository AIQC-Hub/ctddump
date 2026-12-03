import polars as pl, sys
for stem in sys.argv[1:]:
    lf=pl.scan_parquet(f'/scratch/data/aiqc_v2/ctddump/dedup/markdup/{stem}.parquet')
    lf=lf.with_columns(pl.when(pl.col('mixed_by').str.contains('stored')).then(pl.lit('mixed')).when(pl.col('cast_pass')=='up').then(pl.lit('up')).otherwise(pl.lit('down')).alias('src_pass')).drop('cast_pass','mixed_by','is_dup')
    lf.sink_parquet(f'in/{stem}.parquet', row_group_size=100_000)
    print(stem, flush=True)
