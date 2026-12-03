import polars as pl, sys, os
pl.Config.set_tbl_rows(100); pl.Config.set_tbl_width_chars(250)
tag=sys.argv[1]
stems=['nrt_ar_ar','nrt_ar_gl','cora_ar','nrt_bo_bo','cora_bo','nrt_mo_mo','nrt_mo_gl','cora_mo']
old=pl.read_parquet('../m2/profiles_all.parquet').select('stem','platform_code','profile_no',pl.col('cast_pass').alias('old_pass'),pl.col('mixed_by').alias('old_by'))
new=[]
for s in stems:
    f=f'rep_{tag}/{s}.profiles.tsv'
    if not os.path.exists(f): continue
    d=pl.read_csv(f,separator='\t',quote_char=None,infer_schema_length=0,missing_utf8_is_empty_string=True).select('platform_code',pl.col('profile_no').cast(pl.UInt32),'cast_pass','mixed_by','density_ratio','gap_irregularity','branches_temp_ratio','branches_psal_ratio','branches_psal_sep')
    new.append(d.with_columns(pl.lit(s).alias('stem')))
new=pl.concat(new)
done=new['stem'].unique().to_list()
j=old.filter(pl.col('stem').is_in(done)).join(new,on=['stem','platform_code','profile_no'],how='left').with_columns(pl.col('cast_pass').fill_null('down'),pl.col('mixed_by').fill_null(''))
# per product moves
mv=j.with_columns(
  ((pl.col('old_pass')!='mixed')&(pl.col('cast_pass')=='mixed')).alias('to_mixed'),
  ((pl.col('old_pass')=='mixed')&(pl.col('cast_pass')!='mixed')).alias('to_down'))
print('== moves per product (to_mixed by test: branches only / dense only / both / other)')
print(mv.group_by('stem').agg(pl.len().alias('profiles'),(pl.col('old_pass')=='mixed').sum().alias('mixed_041'),(pl.col('cast_pass')=='mixed').sum().alias('mixed_new'),
   pl.col('to_mixed').sum(),(pl.col('to_mixed')&(pl.col('old_pass')=='up')).sum().alias('up_to_mixed'),pl.col('to_down').sum(),
   (pl.col('to_mixed')&pl.col('mixed_by').str.contains('branches')).sum().alias('tm_branches'),
   (pl.col('to_mixed')&pl.col('mixed_by').str.contains('dense')).sum().alias('tm_dense'),
   (pl.col('mixed_by').str.contains('branches')).sum().alias('n_branches'),(pl.col('mixed_by').str.contains('dense')).sum().alias('n_dense')).sort('stem').to_pandas().to_string())
sg=pl.read_parquet('../m2/singles.parquet').select('stem','platform_code','profile_no').unique()
sj=sg.join(j,on=['stem','platform_code','profile_no'],how='left')
print('sampled singles (down in 0.41) marked now: %d of %d'%((sj['cast_pass']=='mixed').sum(),sj.height))
print(mv.filter('to_down').select('stem','platform_code','profile_no','old_by','cast_pass').head(20))
lab=pl.read_csv('/scratch/workspace/nrtqc-diff/docs/handoff_ctddump_review_labels.tsv',separator='\t',quote_char=None,infer_schema_length=0).with_columns(pl.col('profile_no').cast(pl.UInt32))
L=lab.join(j,left_on=['ctddump_stem','platform_code','profile_no'],right_on=['stem','platform_code','profile_no'],how='left')
L=L.with_columns((pl.col('cast_pass_right')=='mixed').alias('mixed'))
print('== labels: marked mixed now / in 0.41')
print(L.group_by('label').agg(pl.len(),pl.col('mixed').sum().alias('now'),(pl.col('old_pass')=='mixed').sum().alias('041'),pl.col('mixed').null_count().alias('not_run')).sort('label'))
print(L.filter(pl.col('label').is_in(['M','M?','U','check'])).select('id','label','platform_code','profile_no','old_by','cast_pass_right','mixed_by','density_ratio','gap_irregularity','branches_psal_ratio','branches_psal_sep').sort('label','id'))
print(L.filter(~pl.col('label').is_in(['M','M?','U','check']),pl.col('mixed')).select('id','label','group','platform_code','profile_no','old_by','mixed_by','density_ratio','gap_irregularity','branches_psal_ratio','branches_temp_ratio'))
