# One row per profile (0.42 marks, 0.41 marks, marks on its rows, kept by dedup) -> prof_<stem>.parquet.
import polars as pl, sys
B='/scratch/data/aiqc_v2/ctddump/dedup'
for stem in sys.argv[1:]:
    lf=pl.scan_parquet(f'{B}/markdup/{stem}.parquet').with_row_index('row')
    p=(lf.group_by('platform_code','profile_no').agg(pl.col('row').min(),pl.len().alias('n'),
       pl.col('profile_timestamp').first(),pl.col('longitude').first(),pl.col('latitude').first(),
       pl.col('cast_pass').first(),pl.col('mixed_by').first(),pl.col('pass_severity').first(),pl.col('pass_reason').first(),
       pl.col('filename').first(),
       *[(pl.col('direction')==m).any().alias('m'+m) for m in 'ADU'], (pl.col('direction')=='').any().alias('mfill'), pl.col('direction').is_null().any().alias('mnone'))).collect(engine='streaming').sort('row')
    p=p.with_columns(pl.concat_str([pl.when(pl.col('m'+m)).then(pl.lit(m+'+')).otherwise(pl.lit('')) for m in ['A','D','U','fill','none']]).str.strip_chars_end('+').alias('marks')).drop('mA','mD','mU','mfill','mnone')
    o=pl.scan_parquet(f'{B}/markdup_old/{stem}.parquet').group_by('platform_code','profile_no').agg(pl.col('cast_pass').first().alias('old'),pl.col('mixed_by').first().alias('old_by')).collect(engine='streaming')
    p=p.join(o,on=['platform_code','profile_no'],how='left')
    p=p.with_columns(pl.col('profile_timestamp').dt.strftime('%Y-%m-%d').alias('kt'),
       pl.col('longitude').round(3,mode='half_away_from_zero').alias('kx'),
       pl.col('latitude').round(3,mode='half_away_from_zero').alias('ky'),(pl.col('cast_pass')=='up').alias('ku'))
    nokey=p.filter(pl.col('kt').is_null()|pl.col('kx').is_nan()|pl.col('ky').is_nan())
    kept=p.join(nokey.select('row'),on='row',how='anti').sort(['n','row'],descending=[True,False]).unique(['kt','kx','ky','ku'],keep='first')
    keep=pl.concat([kept.select('row'),nokey.select('row')]).with_columns(pl.lit(True).alias('kept'))
    p=p.join(keep,on='row',how='left').with_columns(pl.col('kept').fill_null(False)).drop('kt','kx','ky','ku','longitude','latitude','profile_timestamp')
    p.write_parquet(f'prof_{stem}.parquet'); print(stem, p.height, p['kept'].sum(), flush=True)
