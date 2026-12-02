# `concat`

Merge many files from a directory tree into a **single** file.

```
ctddump concat convert [OPTIONS] <src_dir> <output_file>
ctddump concat header  [OPTIONS] <src_dir> <output_file>
```

- `concat convert` merges **Parquet** data files.
- `concat header` merges **YAML** metadata files.

## `concat convert`

By default the merge re-assigns `profile_no` and `observation_no` so that
profile numbers are unique and sequential within each platform, and
**sorts each profile's observations by increasing pressure**. Its behaviour is
controlled by a few flags:

| Flag | Effect |
|------|--------|
| *(default)* | Renumber; sort by `platform_code, profile_timestamp, longitude, latitude, pres`; drop rows with missing `pres`; use all cores. |
| `--no-renumber` | Merge as-is, without re-assigning `profile_no` / `observation_no`. |
| `--no-pres-sort` | Sort without `pres`, keeping each profile's observations in their original source order instead of reordering by pressure. |
| `--keep-na-pres` | Keep rows whose `pres` is null/NaN (dropped by default). |
| `--threads N` | Cap the worker count (default: all cores). `--threads 1` is the sequential, lowest-memory path. |
| `--pattern <GLOB>` | Merge only files whose name matches the pattern. |

> Renumbering processes platform ranges in parallel via temporary files in the
> output folder. Higher thread counts are faster but use more memory, **the
> merged result is identical either way.**

### Sorting by pressure

The files written by `convert` keep the order of the source NetCDF. The default
merge reorders them: within each profile, observations run from the lowest to
the highest `pres`, and `observation_no` is renumbered `1..N` in that order.
Every other column moves with its row.

- Rows with missing `pres` are dropped before sorting. With `--keep-na-pres`
  they are kept and placed at the end of their profile.
- The sort is stable: observations with the same pressure keep their source
  order (by file path, then by position in the file).
- Profiles are identified by `(platform_code, profile_timestamp, longitude,
  latitude)`. Two profiles from different files with the same four values
  become one `profile_no`, and their observations are interleaved by pressure
  (`filename` still tells them apart).
- `--no-pres-sort` keeps each profile's observations in their source order;
  `--no-renumber` does not sort at all.

See [Row order and numbering](../output-schema.md#row-order-and-numbering) for
the order each step produces. To list the profiles whose source order is not
increasing in pressure, run [`markpres`](./markpres.md) on the same directory
before merging.

### Full casts

Sorting a full down-and-up CTD cast by pressure interleaves its two passes.
The merge itself does not tell them apart: run [`markpres`](./markpres.md) on
the per-file Parquet first, merge its marked copies, and mark the profiles with
[`markpass`](./markpass.md) after the QC and region filters. The merge carries
`markpres`'s columns (`src_profile_no`, `src_observation_no`, `src_direction`,
`src_pass`, `upcast_outcome`, `is_upcast`) like any other, and keys on one of
them: the rows `markpres` marked as a separated upcast (`src_pass = up`) form a
profile of their own, with the platform, time and position of their downcast
and the next `profile_no`. No other profile's number moves. `markpass` later
keeps `src_profile_no` and `src_observation_no` and removes the other four. On unmarked files,
the merge's output is that of ctddump 0.37.2.

### Examples

```bash
# Merge all Parquet files, with profile renumbering (the default)
ctddump concat convert ./parquet merged.parquet

# Merge without renumbering
ctddump concat convert --no-renumber ./parquet merged.parquet

# Keep each profile's observations in their original order
ctddump concat convert --no-pres-sort ./parquet merged.parquet

# Keep rows with missing pres
ctddump concat convert --keep-na-pres ./parquet merged.parquet

# Sequential, lowest-memory merge
ctddump concat convert --threads 1 ./parquet merged.parquet

# Merge only a subset
ctddump concat convert --pattern "AR_PR_CT_*.parquet" ./parquet merged.parquet

# Merge the copies that markpres marked
ctddump concat convert ./marked merged.parquet
```

## `concat header`

Merges YAML header files, each file contributes its top-level keys to the
combined output. An error is raised if any two files share the same key.

```bash
ctddump concat header ./yaml merged.yaml
```
