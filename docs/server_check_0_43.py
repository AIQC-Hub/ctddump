# server_check_0_43.py: the tables for docs/report_back_records.md, from a 0.43
# run of the chain (see server_check_0_43.sh, which calls this).
#
#   python3 server_check_0_43.py CHECK_DIR [-r RECORDS_TSV] [-l LABELS_TSV]
#
# CHECK_DIR holds prof42_<stem>.parquet (the 0.42 profiles, written by
# server_check_0_43.sh before the run); this script writes prof43_<stem>.parquet
# and rec43_<stem>.parquet there. Run from the pipeline root.
import argparse, json, os
import polars as pl

S = ['nrt_ar_ar', 'nrt_ar_gl', 'cora_ar', 'nrt_bo_bo', 'cora_bo', 'nrt_mo_mo', 'nrt_mo_gl', 'cora_mo']
FACTS = ['temp_resolution', 'psal_resolution', 'n_pres', 'pres_density', 'pres_density_ratio', 'pres_irregularity',
         'pres_source', 'branches_temp_sep', 'branches_temp_ratio', 'branches_temp_switch', 'branches_psal_sep',
         'branches_psal_ratio', 'branches_psal_switch']
pl.Config.set_tbl_rows(200); pl.Config.set_tbl_cols(30); pl.Config.set_tbl_width_chars(250)
pl.Config.set_tbl_hide_dataframe_shape(True)

ap = argparse.ArgumentParser()
ap.add_argument('check')
ap.add_argument('-r', '--records')
ap.add_argument('-l', '--labels')
a = ap.parse_args()
C = a.check


def head(t):
    print(f'\n== {t}', flush=True)


def prof43(s):
    """One row per profile of the 0.43 markdup output, and one per source record."""
    p, r = f'{C}/prof43_{s}.parquet', f'{C}/rec43_{s}.parquet'
    if not os.path.exists(p):
        lf = pl.scan_parquet(f'output/dedup/markdup/{s}.parquet')
        cols = lf.collect_schema().names()
        keep = ['cast_pass', 'mixed_by', 'is_dup', 'dup_group', 'dup_reason', 'dup_keep'] + [c for c in ['dup_drop'] + FACTS if c in cols]
        (lf.group_by('platform_code', 'profile_no')
         .agg(pl.col('filename').first(), *[pl.col(c).first() for c in keep], pl.len().alias('n_obs'))
         .collect(engine='streaming').write_parquet(p))
        (lf.group_by('platform_code', 'filename', 'src_profile_no', 'profile_no').len()
         .collect(engine='streaming').write_parquet(r))
    return pl.read_parquet(p), pl.read_parquet(r)


old = {s: pl.read_parquet(f'{C}/prof42_{s}.parquet') for s in S if os.path.exists(f'{C}/prof42_{s}.parquet')}
new = {}
rec = {}
for s in S:
    if os.path.exists(f'output/dedup/markdup/{s}.parquet'):
        new[s], rec[s] = prof43(s)
        if 'dup_drop' not in new[s].columns:  # marked by 0.43.0: dedup kept dup_keep
            new[s] = new[s].with_columns((~pl.col('dup_keep')).alias('dup_drop'))

# The metadata of one file of the run.
for s in S:
    f = f'output/dedup/dedup/{s}.parquet'
    if os.path.exists(f):
        m = pl.read_parquet_metadata(f)
        head(f'Metadata of {f}')
        for k in ['ctddump_version', 'ctddump_step', 'ctddump_settings']:
            print(f'{k}: {m.get(k, "(none)")}')
        print('ctddump_history steps:', [(e['step'], e['version'], e['files']) for e in json.loads(m.get('ctddump_history', '[]'))])
        break

head('T1 Per product, 0.42 and 0.43 (markdup output: profiles, in duplicate groups, removed by dedup, mixed)')
rows = []
for s in S:
    if s not in new:
        continue
    o, n = old.get(s), new[s]
    rows.append(dict(
        stem=s,
        profiles42=o.height if o is not None else None,
        dup42=int(o['is_dup'].sum()) if o is not None else None,
        mixed42=int((o['cast_pass'] == 'mixed').sum()) if o is not None else None,
        profiles43=n.height,
        dup43=int(n['is_dup'].sum()),
        groups43=n['dup_group'].drop_nulls().n_unique(),
        removed43=int(n['dup_drop'].sum()),
        mixed43=int((n['cast_pass'] == 'mixed').sum()),
        mixed43_kept=int(((n['cast_pass'] == 'mixed') & ~n['dup_drop']).sum()),
        profiles43_after=int((~n['dup_drop']).sum()),
    ))
print(pl.DataFrame(rows))

head('T2 Duplicate groups by reason, per product (profiles)')
print(pl.concat([new[s].filter(pl.col('dup_group').is_not_null()).group_by('dup_reason').agg(pl.len().alias('profiles'), pl.col('dup_group').n_unique().alias('groups')).with_columns(pl.lit(s).alias('stem')) for s in new])
      .pivot(on='dup_reason', index='stem', values='profiles').fill_null(0))

head('T3 Mixed, 0.42 profiles kept their numbers: moves by product')
for s in new:
    if s not in old:
        continue
    j = old[s].select('platform_code', 'profile_no', pl.col('cast_pass').alias('p42'), pl.col('mixed_by').alias('by42')).join(
        new[s].select('platform_code', 'profile_no', 'cast_pass', 'mixed_by'), on=['platform_code', 'profile_no'], how='left')
    t = j.select(
        pl.len().alias('profiles42'), pl.col('cast_pass').is_null().sum().alias('gone'),
        ((pl.col('p42') == 'mixed') & (pl.col('cast_pass') != 'mixed')).sum().alias('mixed_to_not'),
        ((pl.col('p42') != 'mixed') & (pl.col('cast_pass') == 'mixed')).sum().alias('not_to_mixed'))
    extra = new[s].join(old[s].select('platform_code', 'profile_no'), on=['platform_code', 'profile_no'], how='anti')
    print(s, t.row(0, named=True), 'new profiles (split-off copies):', extra.height, 'of them mixed:', int((extra['cast_pass'] == 'mixed').sum()),
          'in a group:', int(extra['dup_group'].is_not_null().sum()))
    print('   mixed by test, 0.43:', dict(new[s].filter(pl.col('cast_pass') == 'mixed')['mixed_by'].str.split('+').explode().value_counts().iter_rows()))

if a.records:
    head('T4 handoff_ctddump_records.tsv by product and relation')
    t = pl.read_csv(a.records, separator='\t', infer_schema_length=0).with_columns(pl.col('profile_no').cast(pl.UInt32))
    out = []
    for s in new:
        ts = t.filter(pl.col('ctddump_stem') == s)
        if ts.height == 0:
            continue
        x = (ts.select('platform_code', 'profile_no', 'filename', 'relation', pl.col('cast_pass').alias('tsv_pass'), pl.col('src_profile_nos').str.split(',').alias('sp'))
             .explode('sp').with_columns(pl.col('sp').cast(pl.UInt32).alias('src_profile_no'))
             .join(rec[s].select('platform_code', 'filename', 'src_profile_no', pl.col('profile_no').alias('p43')), on=['platform_code', 'filename', 'src_profile_no'], how='left')
             .join(new[s].select('platform_code', pl.col('profile_no').alias('p43'), 'cast_pass', 'dup_group', 'dup_reason', 'dup_keep', 'dup_drop'), on=['platform_code', 'p43'], how='left')
             # A record that holds a downcast and an upcast is in two profiles,
             # in 0.42 too: count only the profiles of the same pass.
             .filter(pl.when(pl.col('tsv_pass') == 'up').then(pl.col('cast_pass') != 'down').otherwise(pl.col('cast_pass') != 'up')))
        g = x.group_by('platform_code', 'profile_no', 'relation').agg(
            pl.col('p43').drop_nulls().n_unique().alias('n43'),
            pl.col('dup_group').drop_nulls().n_unique().alias('n_groups'),
            pl.col('dup_reason').drop_nulls().str.contains('record|copy').any().alias('by_record'),
            pl.col('p43').filter(~pl.col('dup_drop')).n_unique().alias('n_kept'),
            (pl.col('cast_pass') == 'mixed').any().alias('mixed43'))
        g = g.join(old[s].select('platform_code', 'profile_no', pl.col('cast_pass').alias('p42')), on=['platform_code', 'profile_no'], how='left') if s in old else g.with_columns(pl.lit(None).alias('p42'))
        g.with_columns(pl.lit(s).alias('stem')).write_parquet(f'{C}/records_{s}.parquet')
        out.append(g.group_by('relation').agg(
            pl.len().alias('profiles42'),
            (pl.col('n43') > 1).sum().alias('split'),
            ((pl.col('n43') > 1) & (pl.col('n_groups') == 1) & pl.col('by_record')).sum().alias('split_one_group'),
            ((pl.col('n43') > 1) & (pl.col('n_kept') == 1)).sum().alias('split_one_kept'),
            ((pl.col('n43') > 1) & (pl.col('n_kept') == 0)).sum().alias('split_kept_elsewhere'),
            (pl.col('n43') == 1).sum().alias('joined'),
            (pl.col('n43') == 0).sum().alias('gone'),
            (pl.col('p42') == 'mixed').sum().alias('mixed42'),
            pl.col('mixed43').sum().alias('mixed43')).with_columns(pl.lit(s).alias('stem')))
    print(pl.concat(out).select('stem', pl.exclude('stem')).sort('stem', 'relation'))

head('T2b Profiles in groups by reason, per product: dropped by dedup and kept (0.43.1: only key and copy drop)')
print(pl.concat([new[s].filter(pl.col('dup_group').is_not_null()).group_by('dup_reason').agg(
    pl.len().alias('profiles'), pl.col('dup_drop').sum().alias('dropped'), (~pl.col('dup_drop')).sum().alias('kept'),
    (~pl.col('dup_drop') & ~pl.col('dup_keep')).sum().alias('kept_linked')).with_columns(pl.lit(s).alias('stem')) for s in new])
      .select('stem', pl.exclude('stem')).sort('stem', 'dup_reason'))

head('T5 Pairs per product (markdup --pairs): copy, record and values, values across platform codes')
qc = []
for s in new:
    f = f'output/dedup/markdup/{s}.pairs.tsv'
    if not os.path.exists(f):
        print(s, 'no', f)
        continue
    p = pl.read_csv(f, separator='\t', infer_schema_length=0, schema_overrides={c: pl.Int64 for c in ['n_matched', 'temp_qc_diff', 'psal_qc_diff', 'pres_qc_diff', 'n_obs_a', 'n_obs_b']})
    p = p.with_columns(pl.lit(s).alias('stem'), ((pl.col('temp_qc_diff') + pl.col('psal_qc_diff') + pl.col('pres_qc_diff')) > 0).alias('qc_differs'))
    qc.append(p)
    print(s, dict(p.group_by('reason').len().iter_rows()),
          'values across codes:', p.filter((pl.col('reason') == 'values') & (pl.col('platform_code_a') != pl.col('platform_code_b'))).height)
if qc:
    q = pl.concat(qc)
    head('T6 Copies whose QC disagrees (pairs with any matched level flagged differently), by product and reason')
    print(q.group_by('stem', 'reason').agg(pl.len().alias('pairs'), pl.col('qc_differs').sum().alias('qc_differs'),
                                           (pl.col('temp_qc_diff') > 0).sum().alias('temp'), (pl.col('psal_qc_diff') > 0).sum().alias('psal'),
                                           (pl.col('pres_qc_diff') > 0).sum().alias('pres')).sort('stem', 'reason'))
    print('   by platform (top 15):')
    print(q.filter('qc_differs').group_by('stem', 'platform_code_a').len().sort('len', descending=True).head(15))
    print('   values pairs across platform codes, the code pairs (top 20):')
    print(q.filter((pl.col('reason') == 'values') & (pl.col('platform_code_a') != pl.col('platform_code_b')))
          .group_by('stem', 'platform_code_a', 'platform_code_b').len().sort('len', descending=True).head(20))
    q.filter('qc_differs').write_csv(f'{C}/qc_differs.tsv', separator='\t')
    if 'dt_seconds' in q.columns:
        head('T5b values pairs: time apart and level count, per product')
        v = q.filter(pl.col('reason') == 'values').with_columns(pl.col('dt_seconds').cast(pl.Float64))
        print(v.group_by('stem').agg(
            pl.len().alias('pairs'), (pl.col('platform_code_a') != pl.col('platform_code_b')).sum().alias('across_codes'),
            (pl.col('dt_seconds') < 60).sum().alias('same_minute'), pl.col('dt_seconds').is_between(60, 3600, closed='left').sum().alias('under_1h'),
            (pl.col('dt_seconds') >= 3600).sum().alias('1h_to_24h'), (pl.col('n_obs_a') < 10).sum().alias('under_10_levels'),
            ((pl.col('n_obs_a') < 10) & (pl.col('dt_seconds') >= 3600)).sum().alias('under_10_and_1h_plus')).sort('stem'))

head('T10 FMCY by year at each step (Mediterranean GL NRT and CORA): profiles/with a pressure')
FM = [('per-file', 'output/convert/mo/gl/GL_PR_CT_FMCY.parquet'), ('marked', 'output/convert/marked/mo/gl/GL_PR_CT_FMCY.parquet')]
for st in ['nrt_mo_gl', 'cora_mo']:
    FM += [(f'{st} merged', f'output/convert/{st}.parquet')] + [(f'{st} {d}', f'output/clean/{d}/{st}.parquet') for d in ['dropqc', 'filter', 'markpass', 'dropna']] \
        + [(f'{st} {d}', f'output/dedup/{d}/{st}.parquet') for d in ['markdup', 'dedup']]
fm = []
for label, f in FM:
    if not os.path.exists(f):
        print(label, 'no', f)
        continue
    t = (pl.scan_parquet(f).filter(pl.col('platform_code') == 'FMCY').group_by('profile_no')
         .agg(pl.col('profile_timestamp').first().dt.year().alias('year'), pl.col('pres').is_not_nan().any().alias('has_pres'))
         .collect(engine='streaming'))
    fm.append(t.group_by('year').agg(pl.len().alias('n'), pl.col('has_pres').sum().alias('pres')).with_columns(pl.lit(label).alias('step')))
if fm:
    x = pl.concat(fm).with_columns(pl.format('{}/{}', 'n', 'pres').alias('v'))
    print(x.pivot(on='year', index='step', values='v', sort_columns=True).fill_null('-'))

NAMED = [('cora_bo', '58GD', 5029, 'check'), ('nrt_ar_gl', 'DBFP', 13225, 'check'), ('cora_bo', 'SNGH', 187, 'check'),
         ('cora_ar', 'TFEA', 2690, 'check'), ('cora_ar', 'VRBI2', 609, 'check'),
         ('nrt_bo_bo', 'SJY1', 344, 'missed M'), ('nrt_ar_ar', '3YAR', 1049, 'missed M'), ('nrt_ar_ar', '58JR', 923, 'missed M?'),
         ('nrt_ar_gl', 'CGDT', 1231, 'missed M?'), ('nrt_ar_ar', '3YAR', 1016, 'missed M?'), ('nrt_ar_ar', '58JR', 7759, 'missed M?'),
         ('nrt_ar_ar', '3YAR', 493, 'residual'), ('nrt_ar_ar', '58C7', 362, 'residual'), ('cora_ar', 'JWXY', 131, 'residual'),
         ('nrt_bo_bo', 'DMU1001', 98, 'single'), ('nrt_bo_bo', 'FYN6100014', 490, 'single'), ('nrt_bo_bo', 'FYN6100052', 196, 'single'),
         ('nrt_bo_bo', 'STR0802008', 208, 'single'), ('nrt_bo_bo', 'DMU444', 100, 'single'),
         ('cora_bo', 'ARH170117', 166, 'item 3'), ('cora_bo', 'EXEC004A', 3765, 'item 3')]
head('T7 Named profiles: 0.42 mark, 0.43 mark and duplicates, the profiles holding the same records')
for s, pc, no, why in NAMED:
    if s not in new:
        continue
    o = old[s].filter((pl.col('platform_code') == pc) & (pl.col('profile_no') == no)).select('cast_pass', 'mixed_by').rows() if s in old else []
    r = rec[s].filter((pl.col('platform_code') == pc) & (pl.col('profile_no') == no)).select('filename', 'src_profile_no')
    same = rec[s].join(r, on=['filename', 'src_profile_no']).filter(pl.col('platform_code') == pc)['profile_no'].unique().to_list()
    print(f'{why:10s} {s} {pc}:{no}  0.42 {o}')
    cols = ['profile_no', 'cast_pass', 'mixed_by', 'dup_group', 'dup_reason', 'dup_keep', 'dup_drop', 'n_obs'] + [c for c in ['pres_density_ratio', 'branches_temp_sep', 'branches_temp_ratio', 'branches_psal_sep', 'branches_psal_ratio'] if c in new[s].columns]
    print(new[s].filter((pl.col('platform_code') == pc) & pl.col('profile_no').is_in(sorted(set(same) | {no}))).select(cols).sort('profile_no'))

head('T8 SHIP marked dense, and Baltic NRT branches, 0.43')
for s in new:
    n = new[s]
    print(s, 'SHIP dense:', n.filter((pl.col('platform_code') == 'SHIP') & pl.col('mixed_by').str.contains('dense')).height,
          'branches:', n.filter(pl.col('mixed_by').str.contains('branches')).height,
          'branches alone:', n.filter(pl.col('mixed_by') == 'branches').height)

if a.labels:
    head('T9 Labelled profiles: marked mixed in 0.42 and 0.43, by label')
    lab = pl.read_csv(a.labels, separator='\t', quote_char=None, infer_schema_length=0).with_columns(pl.col('profile_no').cast(pl.UInt32))
    L = []
    for s in new:
        ls = lab.filter(pl.col('ctddump_stem') == s).select('id', 'label', 'group', 'ctddump_stem', 'platform_code', 'profile_no')
        x = ls.join(new[s].select('platform_code', 'profile_no', pl.col('cast_pass').alias('p43'), pl.col('mixed_by').alias('by43')), on=['platform_code', 'profile_no'], how='left')
        if s in old:
            x = x.join(old[s].select('platform_code', 'profile_no', pl.col('cast_pass').alias('p42'), pl.col('mixed_by').alias('by42')), on=['platform_code', 'profile_no'], how='left')
        L.append(x)
    L = pl.concat(L, how='diagonal')
    print(L.group_by('label').agg(pl.len(), (pl.col('p42') == 'mixed').sum().alias('mixed42'), (pl.col('p43') == 'mixed').sum().alias('mixed43'),
                                  pl.col('p43').is_null().sum().alias('not_found43')).sort('label'))
    print('   M marked in 0.42 and not in 0.43:')
    print(L.filter((pl.col('label') == 'M') & (pl.col('p42') == 'mixed') & (pl.col('p43') != 'mixed')))
    print('   ok in the clean group marked in 0.43:')
    print(L.filter((pl.col('label') == 'ok') & (pl.col('group') == 'clean') & (pl.col('p43') == 'mixed')))
    print('   every label whose mark changed:')
    print(L.filter((pl.col('p42') == 'mixed') != (pl.col('p43') == 'mixed')).sort('label', 'id'))

head('T11 Repeated levels inside a profile (obs_dup, 0.43.1: marked, not dropped), after dedup')
R = []
for s in S:
    f = f'output/dedup/dedup/{s}.parquet'
    if not os.path.exists(f) or 'obs_dup' not in pl.scan_parquet(f).collect_schema().names():
        continue
    d = (pl.scan_parquet(f).filter(pl.col('obs_dup') != '')
         .select('platform_code', 'profile_no', 'obs_dup').collect(engine='streaming'))
    n = pl.scan_parquet(f).select(pl.len()).collect().item()
    R.append(dict(product=s, levels=n, copy=(d['obs_dup'] == 'copy').sum(), pres=(d['obs_dup'] == 'pres').sum(),
                  profiles=d.select('platform_code', 'profile_no').unique().height, platforms=d['platform_code'].n_unique()))
    top = d.group_by('platform_code').agg((pl.col('obs_dup') == 'copy').sum().alias('copy'), (pl.col('obs_dup') == 'pres').sum().alias('pres'),
                                          pl.col('profile_no').n_unique().alias('profiles')).sort(pl.col('copy') + pl.col('pres'), descending=True).head(5)
    print(s, 'top platforms:', top.rows())
if R:
    print(pl.DataFrame(R))
