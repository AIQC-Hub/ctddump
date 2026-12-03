# server_check_0_43_baltic.py PAIRS_TSV CORA_DIR OUT_TSV [--limit N]
#
# For each `values` pair across platform codes (markdup --pairs), read both
# profiles' per-profile metadata (every variable on N_PROF alone or N_PROF and
# a STRING dimension: PI_NAME, PROJECT_NAME, DATA_CENTRE, PLATFORM_TYPE,
# WMO_INST_TYPE, ...) from the CORA NetCDF, and say which fields agree: is a
# code pair confirmed by anything besides the values?
#
# Reads the NetCDF with the netCDF4 module; needs no ncdump and no polars.
# Only the files named in the pairs are opened, and only their per-profile
# variables are read. Run it with any python3 that has netCDF4, from the
# pipeline root, after dedup_data.sh:
#
#   python3 server_check_0_43_baltic.py output/dedup/markdup/cora_bo.pairs.tsv \
#       source/INSITU_GLO_PHY_TS_DISCRETE_MY_013_001/cmems_obs-ins_glo_phy-temp-sal_my_cora_irr_202511/baltic \
#       check_0_43/baltic_meta.tsv
#
# --limit N reads only the first N pairs (a quick test).
import csv, datetime as dt, os, sys
from collections import Counter, OrderedDict, defaultdict

import netCDF4
import numpy as np

args = sys.argv[1:]
limit = None
if '--limit' in args:
    i = args.index('--limit')
    limit = int(args[i + 1])
    del args[i:i + 2]
if len(args) != 3:
    sys.exit('usage: server_check_0_43_baltic.py PAIRS_TSV CORA_DIR OUT_TSV [--limit N]')
pairs_tsv, cora, out = args

with open(pairs_tsv, newline='') as fh:
    pairs = [r for r in csv.DictReader(fh, delimiter='\t')
             if r['reason'] == 'values' and r['platform_code_a'] != r['platform_code_b']]
pairs.sort(key=lambda r: (r['filename_a'], r['filename_b']))
if limit is not None:
    pairs = pairs[:limit]
print('values pairs across codes:', len(pairs), flush=True)

paths = {}
for root, _, files in os.walk(cora):
    for f in files:
        if f.endswith('.nc'):
            paths[f[:-3]] = os.path.join(root, f)
print('NetCDF files under', cora + ':', len(paths), flush=True)

# Time, position and identifiers: they place the profile, they don't confirm it.
SKIP = {'JULD', 'JULD_LOCATION', 'TIME', 'LATITUDE', 'LONGITUDE', 'PLATFORM_NUMBER', 'CYCLE_NUMBER',
        'DC_REFERENCE', 'JULD_QC', 'POSITION_QC', 'TIME_QC'}


def text(v):
    """A per-profile value as text: '' when missing."""
    if np.ma.is_masked(v):
        return ''
    if isinstance(v, (bytes, np.bytes_)):
        return v.decode('latin-1').strip()
    if isinstance(v, str):
        return v.strip()
    if isinstance(v, (float, np.floating)):
        return '' if np.isnan(v) else repr(float(v))
    return str(v.item() if hasattr(v, 'item') else v)


def read_file(path):
    """Per-profile variables of one file: {name: [text per profile]}, plus JULD as days."""
    d, julds = {}, None
    with netCDF4.Dataset(path) as nc:
        nc.set_auto_mask(True)
        for name, var in nc.variables.items():
            dims = var.dimensions
            if not dims or dims[0] != 'N_PROF':
                continue
            if len(dims) == 2 and dims[1].startswith('STRING') and var.dtype == np.dtype('S1'):
                # Join the characters here: the files have no _Encoding, so
                # netCDF4's own chartostring is not applied.
                var.set_auto_chartostring(False)
                raw = np.ma.filled(var[:], b'')
                vals = np.array([b''.join(row).decode('latin-1').strip() for row in raw])
            elif len(dims) == 1:
                vals = var[:]
            else:
                continue
            if name in ('JULD', 'TIME') and julds is None:
                julds = (name, var.units, np.ma.filled(np.ma.asarray(vals, dtype=float), np.nan))
            d[name] = [text(v) for v in np.ma.asarray(vals).ravel()] if vals.ndim else [text(vals)]
    return d, julds


cache = OrderedDict()


def read(path):
    if path in cache:
        cache.move_to_end(path)
        return cache[path]
    cache[path] = read_file(path)
    if len(cache) > 64:
        cache.popitem(last=False)
    return cache[path]


def find(d, julds, code, ts):
    """Index of the profile of `code` nearest in time to `ts`, within 90 s."""
    if julds is None:
        return None
    _, units, days = julds
    t = dt.datetime.fromisoformat(ts.replace('T', ' ').rstrip('Z')[:26])
    target = netCDF4.date2num(t, units)
    best = None
    for i, c in enumerate(d.get('PLATFORM_NUMBER', [])):
        if c != code or np.isnan(days[i]):
            continue
        gap = abs(days[i] - target)
        if best is None or gap < best[0]:
            best = (gap, i)
    return None if best is None or best[0] * 86400 > 90 else best[1]


rows = []
for n, r in enumerate(pairs, 1):
    base = dict(code_a=r['platform_code_a'], code_b=r['platform_code_b'],
                profile_no_a=r['profile_no_a'], profile_no_b=r['profile_no_b'],
                same_file=r['filename_a'] == r['filename_b'], dt_seconds=r.get('dt_seconds', ''),
                n_obs=r['n_obs_a'], agree='', differ='')
    fa, fb = paths.get(r['filename_a']), paths.get(r['filename_b'])
    if not fa or not fb:
        rows.append(dict(base, status='file not found'))
        continue
    (da, ja), (db, jb) = read(fa), read(fb)
    ia = find(da, ja, r['platform_code_a'], r['profile_timestamp_a'])
    ib = find(db, jb, r['platform_code_b'], r['profile_timestamp_b'])
    if ia is None or ib is None:
        missing = 'a and b' if ia is None and ib is None else ('a' if ia is None else 'b')
        rows.append(dict(base, status=f'profile not found: {missing}'))
        continue
    agree, differ = [], []
    for k in sorted(set(da) & set(db) - SKIP):
        va = da[k][ia] if ia < len(da[k]) else ''
        vb = db[k][ib] if ib < len(db[k]) else ''
        if va == '' and vb == '':
            continue
        if va == vb:
            agree.append(f'{k}={va}')
        else:
            differ.append(f'{k}:{va}|{vb}')
    rows.append(dict(base, status='ok', agree=';'.join(agree), differ=';'.join(differ)))
    if n % 1000 == 0:
        print(f'  {n} pairs read', flush=True)

os.makedirs(os.path.dirname(out) or '.', exist_ok=True)
cols = ['code_a', 'profile_no_a', 'code_b', 'profile_no_b', 'status', 'same_file', 'dt_seconds', 'n_obs', 'agree', 'differ']
with open(out, 'w', newline='') as fh:
    w = csv.DictWriter(fh, fieldnames=cols, delimiter='\t', extrasaction='ignore')
    w.writeheader()
    w.writerows(rows)
print('written:', out)

print('pairs by status:', dict(Counter(r['status'] for r in rows)))
ok = [r for r in rows if r['status'] == 'ok']
if ok:
    print('pairs in the same file:', sum(r['same_file'] for r in ok), 'of', len(ok))
    fields = defaultdict(lambda: [0, 0])  # field -> [pairs with a value on either side, pairs that agree]
    diffs = Counter()
    for r in ok:
        for x in filter(None, r['agree'].split(';')):
            f = fields[x.split('=', 1)[0]]
            f[0] += 1
            f[1] += 1
        for x in filter(None, r['differ'].split(';')):
            fields[x.split(':', 1)[0]][0] += 1
            diffs[x] += 1
    print('per field, over the pairs where either side has a value:')
    print(f'  {"field":<28} {"pairs":>7} {"agree":>7}')
    for k in sorted(fields):
        print(f'  {k:<28} {fields[k][0]:>7} {fields[k][1]:>7}')
    print('the values that differ most often (top 20):')
    for x, c in diffs.most_common(20):
        print(f'  {c:>7}  {x}')
    print('by code prefix (first 4 characters), the fields that agree on every pair:')
    groups = defaultdict(list)
    for r in ok:
        groups[(r['code_a'][:4], r['code_b'][:4])].append(set(filter(None, r['agree'].split(';'))))
    for (pa, pb), sets in sorted(groups.items(), key=lambda kv: -len(kv[1])):
        print(f'  {pa}/{pb} ({len(sets)}):', sorted(set.intersection(*sets)))
