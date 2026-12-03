import polars as pl
a=pl.read_parquet('profiles_all.parquet')
out=[]
for st in ['nrt_ar_ar','nrt_ar_gl','cora_ar','nrt_bo_bo','cora_bo','nrt_mo_mo','nrt_mo_gl','cora_mo']:
    s=a.filter(pl.col('stem')==st,pl.col('cast_pass')=='down',pl.col('n')>=40,pl.col('n')<=2000).sample(400,seed=7,shuffle=True)
    df=pl.scan_parquet(f'/scratch/data/aiqc_v2/ctddump/dedup/markdup/{st}.parquet').join(s.lazy().select('platform_code','profile_no'),on=['platform_code','profile_no']).select('platform_code','profile_no','observation_no','cast_pass','mixed_by','pres','temp','psal').collect(engine='streaming')
    out.append(df.with_columns(pl.lit(st).alias('stem'))); print(st,df.height,flush=True)
pl.concat(out).write_parquet('singles.parquet')
