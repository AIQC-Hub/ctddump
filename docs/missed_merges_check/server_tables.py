# Run in a scratch directory after server_profiles.py, which writes prof_<stem>.parquet there.
import polars as pl
S=['nrt_ar_ar','nrt_ar_gl','cora_ar','nrt_bo_bo','cora_bo','nrt_mo_mo','nrt_mo_gl','cora_mo']
R=['no_variable','fill','unknown','one_mark','several_marks','against_order','up_unmarked']
def c(df): return f"{df.height:,} ({df['platform_code'].n_unique()})" if df.height else ''
print('T1 stem profiles mixed041 mixed042 down2mixed branches denseonly mixed2down other_by up_changes')
for s in S:
    p=pl.read_parquet(f'prof_{s}.parquet')
    dm=p.filter((pl.col('old')=='down')&(pl.col('cast_pass')=='mixed'))
    br=dm.filter(pl.col('mixed_by').str.contains('branches'))
    do=dm.filter(pl.col('mixed_by')=='dense')
    oth=dm.filter(~pl.col('mixed_by').str.contains('branches')&(pl.col('mixed_by')!='dense'))
    print(s,p.height,(p['old']=='mixed').sum(),(p['cast_pass']=='mixed').sum(),dm.height,br.height,do.height,
          p.filter((pl.col('old')=='mixed')&(pl.col('cast_pass')!='mixed')).height, oth['mixed_by'].unique().to_list()[:5],
          p.filter((pl.col('old')=='up')!=(pl.col('cast_pass')=='up')).height,
          'tests branches',p['mixed_by'].str.contains('branches').sum(),'dense',p['mixed_by'].str.contains('dense').sum())
for lab,flt in (('ALL',None),('DEDUP','kept')):
    print('\n#####',lab)
    for s in S:
        p=pl.read_parquet(f'prof_{s}.parquet')
        if flt: p=p.filter(pl.col('kept'))
        out=[s, 'profiles', p.height]
        for sev in ('error','warning'):
            x=p.filter(pl.col('pass_severity')==sev); out+=[sev, c(x)]
            for r in R:
                y=x.filter(pl.col('pass_reason').str.split('+').list.contains(r))
                if y.height: out+=[r, c(y)]
        print(*out, sep=' | ')
        e=p.filter(pl.col('pass_severity')!='')
        t=e.group_by('cast_pass','pass_reason','marks').agg(pl.len(),pl.col('platform_code').n_unique().alias('pl')).sort('cast_pass','pass_reason','marks')
        for r in t.iter_rows(): print('    ',*r)
