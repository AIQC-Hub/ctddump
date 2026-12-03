# Run in a scratch directory after server_profiles.py, which writes prof_<stem>.parquet there.
import polars as pl
pl.Config.set_tbl_rows(300); pl.Config.set_tbl_width_chars(250)
L=pl.read_csv('/scratch/workspace/ctddump/docs/missed_merges_check/labels_final.tsv',separator='\t',quote_char=None,infer_schema_length=0,missing_utf8_is_empty_string=True).with_columns(pl.col('profile_no').cast(pl.UInt32),pl.col('mixed_by_right').str.replace_all('"','').alias('loc_by'))
P=pl.concat([pl.read_parquet(f'prof_{s}.parquet').select('platform_code','profile_no',pl.col('cast_pass').alias('srv_pass'),pl.col('mixed_by').alias('srv_by'),'pass_severity','pass_reason',pl.col('n').alias('srv_n')).with_columns(pl.lit(s).alias('ctddump_stem')) for s in ['nrt_ar_ar','nrt_ar_gl','cora_ar','nrt_bo_bo','cora_bo','nrt_mo_mo','nrt_mo_gl','cora_mo']])
j=L.join(P,on=['ctddump_stem','platform_code','profile_no'],how='left')
print('level count differs:',(j['n'].cast(pl.Int64)!=j['srv_n']).sum())
d=j.filter(pl.col('loc_by')!=pl.col('srv_by'))
print('mixed_by differs from local 0.42:',d.height)
print(d.select('id','ctddump_stem','platform_code','profile_no','label','loc_by','srv_pass','srv_by','n','srv_n'))
print(j.group_by('label').agg(pl.len(),(pl.col('srv_pass')=='mixed').sum().alias('mixed')).sort('label'))
print(j.filter(pl.col('srv_pass')=='mixed').group_by('pass_severity','pass_reason').len())
