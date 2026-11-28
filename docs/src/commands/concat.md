# `concat`

Merge many files from a directory tree into a **single** file.

```
ctddump concat convert [OPTIONS] <src_dir> <output_file>
ctddump concat header  [OPTIONS] <src_dir> <output_file>
ctddump concat upcast-recount [OPTIONS] <measures_tsv> <prefix>
```

- `concat convert` merges **Parquet** data files.
- `concat header` merges **YAML** metadata files.
- `concat upcast-recount` decides the full casts again at other settings from
  a merge's measures TSV, without merging again (see
  [below](#concat-upcast-recount)).

## `concat convert`

By default the merge re-assigns `profile_no` and `observation_no` so that
profile numbers are unique and sequential within each platform, and
**sorts each profile's observations by increasing pressure**. Before the sort,
it keeps the **downcast of a full down-and-up CTD cast** and drops the upcast
(see [Full casts](#full-casts-keep-the-downcast)). Its behaviour
is controlled by a few flags:

| Flag | Effect |
|------|--------|
| *(default)* | Renumber; sort by `platform_code, profile_timestamp, longitude, latitude, pres`; drop rows with missing `pres`; drop the upcast of full casts; use all cores. |
| `--no-renumber` | Merge as-is, without re-assigning `profile_no` / `observation_no`. |
| `--no-pres-sort` | Sort without `pres`, keeping each profile's observations in their original source order instead of reordering by pressure. |
| `--keep-na-pres` | Keep rows whose `pres` is null/NaN (dropped by default). |
| `--threads N` | Cap the worker count (default: all cores). `--threads 1` is the sequential, lowest-memory path. |
| `--pattern <GLOB>` | Merge only files whose name matches the pattern. |
| `--upcast drop\|keep` | `drop` (default) keeps the downcast of a full cast and drops the upcast; `keep` sorts both passes together, as ctddump 0.37.2 and earlier did. |
| `--min-upcast-levels N` | Fewest levels a pass needs to count as a downcast or an upcast (default: 5). |
| `--min-upcast-rise F` | Smallest rise of an upcast (and descent of a downcast), as a fraction of the record's pressure range (default: 0.5). |
| `--min-upcast-dbar D` | Smallest rise of an upcast (and descent of a downcast), in dbar (default: 5). |
| `--upcast-report <PREFIX>` | Write the casts handled and the records looked at to `<PREFIX>.summary.tsv`, `.profiles.tsv`, `.platforms.tsv` and `.measures.tsv`. |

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
increasing in pressure, run [`checkpres`](./checkpres.md) on the same directory
before merging.

### Full casts: keep the downcast

A full CTD cast goes down to depth and comes back up to the surface. Sorting
both passes by pressure would interleave them: every pressure would hold one
value from the way down and one from the way up, and any test that compares
neighbouring levels would compare the two passes. So, before the sort, the
merge keeps the downcast (the standard CTD profile) and drops the upcast. An
upcast level is dropped whole, every variable with its QC flags and data mode;
the downcast and the profile's time and position are untouched.

The check reads each source **record** (one `profile_no` of one file) in its
stored order, using only levels with a pressure. Let `k` be its deepest level.
The **rise** is how far the levels after `k` come back up (`pres_max` minus the
shallowest of them), the **descent** how far the levels before `k` go down to it.
With the defaults, a pass needs at least 5 levels and must span at least half of
the record's pressure range (`pres_max - pres_min`) and at least 5 dbar. The
floor in dbar keeps a shallow record that steps back a metre or two, from ship
heave, from counting as a cast just because its span is small:

- **A full cast in one record**: the levels before `k` form a downcast and the
  levels after `k` an upcast. The levels after `k` are dropped.
- **A cast split over records**: records of the same file, platform, time and
  position (the records the merge joins into one profile), where at least one is
  a downcast (deepest level at or near its end, no upcast after it) and at least
  one an upcast (deepest level at or near its start, no downcast before it). The
  upcast records are dropped; the downcast records are joined and sorted.
- **Upcast records only**: kept and sorted as before, since they are the only
  copy, and counted.
- **Everything else** is sorted as before: records stored bottom up, small steps
  back from ship heave, a single stray level, and short records whose deepest
  level has too few levels on either side to tell.

`--upcast keep` turns the check off and reproduces the output of ctddump 0.37.2.
With `--upcast-report <PREFIX>` the merge writes four TSVs:

| File | Content |
|------|---------|
| `<PREFIX>.summary.tsv` | One row: the settings, casts in one record, casts split over records, groups with upcast records only, upcast records and levels dropped, platforms and files. |
| `<PREFIX>.profiles.tsv` | One row per cast handled: `filename`, `platform_code`, `profile_no` (every record of the cast, comma-separated), `profile_no_dropped`, `profile_timestamp`, `longitude`, `latitude`, `case` (`one_record`, `split_records` or `up_only`), `n_kept`, `n_dropped`, `pres_min_kept`, `pres_max_kept`, `pres_deepest`, and the upcast record's `rise_dbar` and `rise_share` (the trimmed record of a full cast, or the up record that rises most). |
| `<PREFIX>.platforms.tsv` | The same counts by platform, with the first and last date. |
| `<PREFIX>.measures.tsv` | One row per record the check looked at, including those it left alone: every record of a group in which some record has levels after its deepest (no other group can be handled, at any setting). Columns: `filename`, `platform_code`, `profile_no`, `profile_timestamp`, `longitude`, `latitude`, `n_obs` (rows), `n_pres` (levels with a pressure), `pres_first`, `pres_last`, `pres_min`, `pres_max`, `deepest_index` (0-based, into the levels with a pressure), `n_after`, `descent_dbar`, `descent_share`, `rise_dbar`, `rise_share`, `class` (`full`, `down`, `up` or `neither`) `outcome` (`trimmed`, `dropped`, `kept_down`, `kept_up_only` or `sorted`), then `pres_min_before` and `pres_min_after` (the shallowest level before and after the deepest, empty when there is none) and `n_rows_after` (stored rows after the deepest, the rows a trim drops). With these, the thresholds can be set in the gaps of the distributions, and `concat upcast-recount` can decide the records again at other settings. |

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

# Report the full casts whose upcast was dropped
ctddump concat convert --upcast-report report/upcast/merged ./parquet merged.parquet

# Keep both passes of full casts (ctddump 0.37.2 behaviour)
ctddump concat convert --upcast keep ./parquet merged.parquet
```

## `concat upcast-recount`

Reads the `<PREFIX>.measures.tsv` of one merge and writes the four upcast
reports that `concat convert --upcast-report` would write at other settings,
without merging again. The measures do not depend on the settings, and the
TSV holds every record of every group that could be handled at some setting,
so the reports are the same, byte for byte, as a full merge at those settings
would write. A recount takes seconds where a merge can take hours, which makes
it the way to compare settings (`convert_data.sh sweep` uses it).

```bash
ctddump concat upcast-recount [OPTIONS] <measures_tsv> <prefix>
```

| Option | Description |
|--------|-------------|
| `--min-upcast-levels <N>` | As for `concat convert` (default `5`). |
| `--min-upcast-rise <FRACTION>` | As for `concat convert` (default `0.5`). |
| `--min-upcast-dbar <DBAR>` | As for `concat convert` (default `5`). |

The measures must come from `concat convert --upcast-report` of ctddump 0.38 or
later, which writes the `pres_min_before`, `pres_min_after` and `n_rows_after`
columns; an older file is refused with a message saying so. The other merge
options (`--keep-na-pres`, `--pattern` and so on) are those of the merge that
wrote the measures.

```bash
# The merge's reports at 3 levels per pass instead of 5
ctddump concat upcast-recount --min-upcast-levels 3 \
  report/upcast/merged.measures.tsv report/upcast/sweep/L3/merged
```

## `concat header`

Merges YAML header files, each file contributes its top-level keys to the
combined output. An error is raised if any two files share the same key.

```bash
ctddump concat header ./yaml merged.yaml
```
