# `markdup`

Mark duplicate profiles in a produced **Parquet** data file, and write a TSV
listing them.

```
ctddump markdup [OPTIONS] <src.parquet> <dest.parquet> <dups.tsv>
```

A duplicate is the same cast stored more than once. Profiles are linked in
four ways (the **reason**):

- **`copy`** (from 0.43.1): a copy with the same values, two records of one
  file with the same platform, time and position, the same pressures, and
  temperature and salinity within 0.01 at every level (identical, or one stored
  at lower precision). Their QC flags may differ.
- **`record`**: the same file, platform, time and position, otherwise: the
  cast at another binning, with shifted or stretched pressures, or different
  data. Since 0.43, [`markpres`](./markpres.md) keeps records that overlap in
  pressure apart instead of joining them, so a cast stored twice in one file
  becomes two profiles, linked here.
- **`key`**: the same key, built from `profile_timestamp` formatted with a
  strftime string (**date only**, `%Y-%m-%d`, by default) and `longitude` and
  `latitude` rounded to **3 decimals** by default. `platform_code` is not part
  of the key, so duplicates are found across platforms.
- **`values`**: the same data under a key of its own, often under another
  platform code (a station code and its alias, for instance). Both profiles
  have the same number of levels (at least 5), are at most 24 h and 0.1° apart,
  and, level by level in pressure order, their temperature and salinity differ
  by at most 0.005, and their pressure by at most 0.1 dbar plus 1% (pressure
  converted from depth).

Linked profiles form one **group**. When the file has
[`markpass`](./markpass.md)'s `cast_pass` column, an `up` profile is only
linked to other `up` profiles: a downcast and its own upcast are two passes, not
two copies. A profile with a NaN position or a null timestamp is never linked.

Only the obvious duplicates are marked to be **dropped** (`dup_drop`, from
0.43.1):

- by `key`, as in ctddump 0.42: the records of one file linked by `copy` or
  `record` count as one profile (0.42 joined them), and of the profiles with
  one key the one with the most levels is kept, then the first in the file;
  the others are dropped, all their records;
- by `copy`: of copies the first in the file is kept.

Profiles linked by `record` or `values` are all kept. In each group one
profile **stands for the group** (`dup_keep`): of the profiles not dropped, the
one with the most levels, then the first in the file. QC flags take no part in
either choice (from 0.43.1; 0.43.0 preferred the copy with fewer bad flags).

Two streaming passes bound memory: the second reads only the levels of the
profiles to compare.

## Columns added

Constant within a profile:

| Column | Type | Meaning |
|--------|------|---------|
| `is_dup` | Boolean | The profile is in a group (the kept one too) |
| `dup_group` | UInt32 | The group's id; null outside a group |
| `dup_reason` | String | How the profile is linked: `copy`, `record`, `key`, `values`, joined by `+` |
| `dup_keep` | Boolean | The profile stands for its group; `true` outside a group |
| `dup_drop` | Boolean | [`dedup`](./dedup.md) drops this profile (from 0.43.1) |

Per level (from 0.43.1). Repeated levels inside a profile are only marked,
never dropped: what to do with them is left to the user.

| Column | Type | Meaning |
|--------|------|---------|
| `obs_dup` | String | The level repeats the pressure of an earlier level of its profile (in row order): `copy` with the same temperature and salinity (missing equals missing), `pres` with other values; `""` otherwise |
| `obs_dup_of` | UInt32 | The `observation_no` of the first level with that pressure; null otherwise |

## Options

| Option | Default | Meaning |
|--------|---------|---------|
| `--time-format <FMT>` | `%Y-%m-%d` | strftime format applied to `profile_timestamp` for the key |
| `--decimals <N>` | `3` | decimal places `longitude`/`latitude` are rounded to |
| `--round-mode <MODE>` | `round` | `round`, `floor`, `ceil`, or `trunc` |
| `--no-values` | off | do not look for the same values under another key |
| `--values-max-hours <H>` | `24` | same values: largest time difference |
| `--values-max-deg <DEG>` | `0.1` | same values: largest difference in longitude and in latitude |
| `--values-min-levels <N>` | `5` | same values: fewest levels |
| `--values-tolerance <V>` | `0.005` | same values: largest temperature and salinity difference |
| `--values-pres-tolerance <DBAR>` | `0.1` | same values: largest pressure difference, plus the share below |
| `--values-pres-share <F>` | `0.01` | same values: share of the pressure added to the above |
| `--copy-tolerance <V>` | `0.01` | `copy`: largest temperature and salinity difference between records with the same pressures; `0` for identical values |
| `--pairs <TSV>` | none | also write the linked pairs and how their QC flags differ |

## Outputs

1. **`dest.parquet`**: the input plus the seven columns above.
2. **`dups.tsv`**: one row per profile in a group, sorted by `dup_group`:
   `dup_group, platform_code, profile_no, profile_time, profile_timestamp,
   longitude, latitude, n_obs, filename, n_bad, dup_reason, dup_keep,
   dup_drop`.
3. **`--pairs` TSV**: one row per pair of profiles linked by `copy`, `record`
   or `values`: `dup_group, reason`, then `platform_code`, `profile_no`,
   `filename` and `profile_timestamp` of each (`_a`, `_b`), `dt_seconds` (the
   time apart), `n_obs` and `n_bad` of each, `kept` (the one that stands for
   the group: `a`, `b` or empty), `dropped` (`a`, `b`, `both` or empty),
   `n_matched` (levels matched by pressure), and
   `temp_qc_diff`, `psal_qc_diff`, `pres_qc_diff` (matched levels whose flags
   differ). A copy whose QC disagrees with its twin shows here.

```bash
# Default rules
ctddump markdup --pairs pairs.tsv merged.parquet marked.parquet duplicates.tsv

# The 0.42 rule only: the key, no values
ctddump markdup --no-values merged.parquet marked.parquet dups.tsv
```

Use [`dedup`](./dedup.md) to then drop the profiles marked `dup_drop`, and
[`report parquet`](./report.md) to summarise the duplicate counts.
