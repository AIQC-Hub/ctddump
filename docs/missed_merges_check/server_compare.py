# 0.42 (dedup/markdup) against 0.41 (dedup/markdup_old): profiles, rows, is_dup, marks, severity counts.
import polars as pl, sys
B = '/scratch/data/aiqc_v2/ctddump/dedup'
REASONS = ['no_variable', 'fill', 'unknown', 'one_mark', 'several_marks', 'against_order', 'up_unmarked']
for stem in sys.argv[1:]:
    new = pl.scan_parquet(f'{B}/markdup/{stem}.parquet')
    old = pl.scan_parquet(f'{B}/markdup_old/{stem}.parquet')
    key = ['platform_code', 'profile_no']
    pn = (new.group_by(key).agg(
        pl.len().alias('n'), pl.col('cast_pass').first(), pl.col('pass_severity').first(),
        pl.col('pass_reason').first(), pl.col('is_dup').first(),
        pl.col('direction').is_null().sum().alias('dnull'),
        (pl.col('direction') == '').sum().alias('dfill'),
        pl.col('cast_pass').n_unique().alias('u1'), pl.col('pass_reason').n_unique().alias('u2'),
        pl.col('src_profile_no').is_null().sum().alias('srcnull'),
    )).collect(engine='streaming')
    po = (old.group_by(key).agg(pl.len().alias('n_old'), pl.col('cast_pass').first().alias('cp_old'),
                                pl.col('is_dup').first().alias('dup_old'))).collect(engine='streaming')
    j = pn.join(po, on=key, how='full', coalesce=True)
    print(f'== {stem}')
    print(' profiles new/old:', pn.height, po.height, ' rows new/old:', pn['n'].sum(), po['n_old'].sum(),
          ' only-new:', j['n_old'].is_null().sum(), ' only-old:', j['n'].is_null().sum(),
          ' rowcount diff:', (j['n'] != j['n_old']).sum(),
          ' is_dup diff:', (j['is_dup'] != j['dup_old']).sum())
    print(' per-profile non-constant cast_pass/reason:', (pn['u1'] > 1).sum(), (pn['u2'] > 1).sum(),
          ' src_profile_no nulls:', pn['srcnull'].sum())
    print(' rows direction null/fill:', pn['dnull'].sum(), pn['dfill'].sum(),
          ' profiles with null/fill:', (pn['dnull'] > 0).sum(), (pn['dfill'] > 0).sum())
    tr = j.group_by('cp_old', 'cast_pass').len().sort('cp_old', 'cast_pass')
    print(' cast_pass old->new:', [(r[0], r[1], r[2]) for r in tr.iter_rows()])
    for label, df in (('all', pn), ('dedup', pn.filter(~pl.col('is_dup')))):
        sev = df.group_by('pass_severity').len().sort('pass_severity')
        out = {r[0] or '-': r[1] for r in sev.iter_rows()}
        mix = (df['cast_pass'] == 'mixed').sum()
        bad = df.filter((pl.col('cast_pass') == 'mixed') != (pl.col('pass_severity') == 'error')).height
        cnt = {}
        for s in ('error', 'warning'):
            d = df.filter(pl.col('pass_severity') == s)
            for r in REASONS:
                c = d.filter(pl.col('pass_reason').str.split('+').list.contains(r))
                if c.height:
                    cnt[f'{s}.{r}'] = f"{c.height} ({c['platform_code'].n_unique()})"
            cnt[f'{s}.platforms'] = d['platform_code'].n_unique()
        print(f' [{label}] profiles {df.height} mixed {mix} severity {out} mixed!=error {bad}')
        print(f' [{label}] reasons {cnt}')
