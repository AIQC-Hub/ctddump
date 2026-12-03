import polars as pl
outs=[]
for stem in ['nrt_ar_ar','nrt_ar_gl','cora_ar','nrt_bo_bo','cora_bo','nrt_mo_mo','nrt_mo_gl','cora_mo']:
    lf=pl.scan_parquet(f'/scratch/data/aiqc_v2/ctddump/dedup/markdup/{stem}.parquet')
    df=lf.group_by('platform_code','profile_no').agg(pl.len().alias('n'), pl.col('pres').min().alias('pmin'), pl.col('pres').max().alias('pmax'), pl.col('cast_pass').first(), pl.col('mixed_by').first(),
        pl.col('profile_timestamp').first().dt.year().alias('year')).collect(engine='streaming')
    outs.append(df.with_columns(pl.lit(stem).alias('stem')))
    print(stem, df.height, flush=True)
pl.concat(outs).write_parquet('profiles_all.parquet')
