import polars as pl, sys
lab = pl.read_csv('/scratch/workspace/nrtqc-diff/docs/handoff_ctddump_review_labels.tsv', separator='\t', quote_char=None, infer_schema_length=0)
lab = lab.with_columns(pl.col('profile_no').cast(pl.UInt32))
extra = pl.DataFrame({'ctddump_stem':['nrt_ar_ar']*3,'platform_code':['LCLJ']*3,'profile_no':[318,335,758],'label':['M']*3,'id':['x318','x335','x758']}).with_columns(pl.col('profile_no').cast(pl.UInt32))
keys = pl.concat([lab.select('ctddump_stem','platform_code','profile_no'), extra.select('ctddump_stem','platform_code','profile_no')]).unique()
out=[]
for stem, g in keys.group_by('ctddump_stem'):
    stem=stem[0]
    lf = pl.scan_parquet(f'/scratch/data/aiqc_v2/ctddump/dedup/markdup/{stem}.parquet')
    df = lf.join(g.lazy().select('platform_code','profile_no'), on=['platform_code','profile_no'], how='inner').select(
        'platform_code','profile_no','profile_timestamp','observation_no','filename','cast_pass','mixed_by','pres','temp','psal','temp_qc','psal_qc','pres_qc').collect(engine='streaming')
    out.append(df.with_columns(pl.lit(stem).alias('stem')))
    print(stem, df.height, file=sys.stderr)
pl.concat(out).write_parquet('labelled.parquet')
