# server_check_0_43_baltic.py PAIRS_TSV CORA_DIR OUT_TSV: for each `values`
# pair across platform codes (markdup --pairs), read both profiles' per-profile
# metadata (every N_PROF variable: PI_NAME, PROJECT_NAME, DATA_CENTRE,
# PLATFORM_TYPE, WMO_INST_TYPE, ...) from the CORA NetCDF with ncdump, and say
# which fields agree: is a code pair confirmed by anything besides the values?
# Called by server_check_0_43.sh for Baltic CORA. Needs ncdump and polars.
import re, subprocess, sys, glob, os
from collections import defaultdict
import polars as pl

pairs_tsv, cora, out = sys.argv[1:4]
p = pl.read_csv(pairs_tsv, separator='\t', infer_schema_length=0)
p = p.filter((pl.col('reason') == 'values') & (pl.col('platform_code_a') != pl.col('platform_code_b')))
print('values pairs across codes:', p.height, flush=True)

paths = {os.path.basename(f)[:-3]: f for f in glob.glob(f'{cora}/**/*.nc', recursive=True)}


def prof_vars(f):
    h = subprocess.run(['ncdump', '-h', f], capture_output=True, text=True).stdout
    # (name, one character per profile)
    return [(m.group(2), m.group(1) == 'char' and not m.group(3))
            for m in re.finditer(r'^\s+(char|int|byte|short|float|double) (\w+)\(N_PROF(, STRING\d+)?\) ;', h, re.M)]


cache = {}


def read(f):
    if f in cache:
        return cache[f]
    names = prof_vars(f)
    chars = {n for n, c in names if c}
    txt = subprocess.run(['ncdump', '-v', ','.join(n for n, _ in names), f], capture_output=True, text=True).stdout
    data = txt.split('\ndata:\n', 1)[1]
    d = {}
    for m in re.finditer(r'\n (\w+) =\s*(.*?);', data, re.S):
        name, body = m.group(1), m.group(2)
        if name in chars:
            d[name] = [c.strip() for c in ''.join(re.findall(r'"((?:[^"\\]|\\.)*)"', body))]
        elif body.lstrip().startswith('"'):
            d[name] = [s.strip() for s in re.findall(r'"((?:[^"\\]|\\.)*)"', body)]
        else:
            d[name] = [v.strip() for v in body.replace('\n', ' ').split(',')]
    cache.clear() if len(cache) > 50 else None
    cache[f] = d
    return d


def find(d, code, ts):
    """Index of the profile of `code` nearest in time (JULD days since 1950)."""
    t = (pl.Series([ts]).str.to_datetime().dt.epoch('s')[0] / 86400.0) + 7305.0  # 1950 to 1970 is 7305 days
    best = None
    for i, c in enumerate(d.get('PLATFORM_NUMBER', [])):
        if c != code:
            continue
        try:
            dt = abs(float(d['JULD'][i]) - t) if 'JULD' in d else abs(float(d['TIME'][i]) - t)
        except (ValueError, KeyError):
            continue
        if best is None or dt < best[0]:
            best = (dt, i)
    return None if best is None or best[0] > 1e-3 else best[1]


rows = []
SKIP = {'JULD', 'JULD_LOCATION', 'TIME', 'LATITUDE', 'LONGITUDE', 'PLATFORM_NUMBER', 'CYCLE_NUMBER', 'DC_REFERENCE', 'JULD_QC', 'POSITION_QC', 'TIME_QC'}
for r in p.sort('filename_a').iter_rows(named=True):
    fa, fb = paths.get(r['filename_a']), paths.get(r['filename_b'])
    if not fa or not fb:
        rows.append(dict(code_a=r['platform_code_a'], code_b=r['platform_code_b'], status='file not found'))
        continue
    da, db = read(fa), read(fb)
    ia, ib = find(da, r['platform_code_a'], r['profile_timestamp_a']), find(db, r['platform_code_b'], r['profile_timestamp_b'])
    if ia is None or ib is None:
        rows.append(dict(code_a=r['platform_code_a'], code_b=r['platform_code_b'], status='profile not found'))
        continue
    agree, differ = [], []
    for k in sorted(set(da) & set(db) - SKIP):
        va, vb = da[k][ia] if ia < len(da[k]) else None, db[k][ib] if ib < len(db[k]) else None
        if va in (None, '') and vb in (None, ''):
            continue
        (agree if va == vb else differ).append(f'{k}={va}' if va == vb else f'{k}:{va}|{vb}')
    rows.append(dict(code_a=r['platform_code_a'], code_b=r['platform_code_b'], status='ok', same_file=r['filename_a'] == r['filename_b'],
                     dt_seconds=r.get('dt_seconds'), n_obs=r['n_obs_a'], agree=';'.join(agree), differ=';'.join(differ)))
o = pl.DataFrame(rows, infer_schema_length=None)
o.write_csv(out, separator='\t')
print(o.group_by('status').len())
ok = o.filter(pl.col('status') == 'ok')
if ok.height:
    print('pairs in the same file:', int(ok['same_file'].sum()), 'of', ok.height)
    f = (ok.select(pl.col('agree').str.split(';').alias('x')).explode('x').select(pl.col('x').str.split('=').list.first().alias('field')).with_columns(pl.lit(True).alias('same'))
         .vstack(ok.select(pl.col('differ').str.split(';').alias('x')).explode('x').select(pl.col('x').str.split(':').list.first().alias('field')).with_columns(pl.lit(False).alias('same')))
         .filter(pl.col('field') != ''))
    print('per field, over the pairs where either side has a value:')
    print(f.group_by('field').agg(pl.len().alias('pairs'), pl.col('same').sum().alias('agree')).sort('field'))
    print('the values that differ most often (top 20):')
    print(ok.select(pl.col('differ').str.split(';').alias('x')).explode('x').filter(pl.col('x') != '').group_by('x').len().sort('len', descending=True).head(20))
    print('by code prefix, the fields that agree on every pair:')
    for (pa, pb), g in ok.group_by(pl.col('code_a').str.slice(0, 4), pl.col('code_b').str.slice(0, 4)):
        sets = [set(x.split(';')) - {''} for x in g['agree']]
        print(f'  {pa}/{pb} ({g.height}):', sorted(set.intersection(*sets)) if sets else [])
