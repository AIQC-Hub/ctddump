# `markdup`

Mark duplicate profiles in a produced **Parquet** data file, and write a TSV
listing them.

```
ctddump markdup [OPTIONS] <src.parquet> <dest.parquet> <dups.tsv>
```

A duplicate is the same cast stored more than once. Profiles are linked in
three ways (the **reason**):

- **`record`**: the same file, platform, time and position. Since 0.43,
  [`markpres`](./markpres.md) keeps records that overlap in pressure apart
  instead of joining them, so a cast stored twice in one file becomes two
  profiles, linked here.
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

In each group one profile is **kept**: the one with the most levels, then the
fewest levels with a bad flag (`3` or `4` in `temp_qc`, `psal_qc` or
`pres_qc`), then the first in the file.

Two streaming passes bound memory: the second reads only the levels of the
profiles to compare.

## Columns added

Constant within a profile:

| Column | Type | Meaning |
|--------|------|---------|
| `is_dup` | Boolean | The profile is in a group (the kept one too) |
| `dup_group` | UInt32 | The group's id; null outside a group |
| `dup_reason` | String | How the group is linked: `record`, `key`, `values`, joined by `+` |
| `dup_keep` | Boolean | [`dedup`](./dedup.md) keeps this profile (the kept one of its group, or no group) |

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
| `--pairs <TSV>` | none | also write the linked pairs and how their QC flags differ |

## Outputs

1. **`dest.parquet`**: the input plus the four columns above.
2. **`dups.tsv`**: one row per profile in a group, sorted by `dup_group`:
   `dup_group, platform_code, profile_no, profile_time, profile_timestamp,
   longitude, latitude, n_obs, filename, n_bad, dup_reason, dup_keep`.
3. **`--pairs` TSV**: one row per pair of profiles linked by `record` or
   `values`: `dup_group, reason`, then `platform_code`, `profile_no`,
   `filename`, `profile_timestamp`, `n_obs` and `n_bad` of each (`_a`, `_b`),
   `kept` (`a`, `b` or empty), `n_matched` (levels matched by pressure), and
   `temp_qc_diff`, `psal_qc_diff`, `pres_qc_diff` (matched levels whose flags
   differ). A copy whose QC disagrees with its twin shows here.

```bash
# Default rules
ctddump markdup --pairs pairs.tsv merged.parquet marked.parquet duplicates.tsv

# The 0.42 rule only: the key, no values
ctddump markdup --no-values merged.parquet marked.parquet dups.tsv
```

Use [`dedup`](./dedup.md) to then drop the duplicates, and
[`report parquet`](./report.md) to summarise the duplicate counts.
