# `droppres`

Drop the upcast levels that [`markpres`](./markpres.md) marked, and count the
casts.

```
ctddump droppres [--report <PREFIX>] <src> <dest>
```

`<src>` is a merged Parquet file built from per-file Parquet that went through
`markpres`, so every row carries the four mark columns (`src_profile_no`,
`src_observation_no`, `upcast_outcome`, `is_upcast`). A file without them is
refused. ctddump 0.39 and later add a fifth, `src_direction`; a file marked
without it (by 0.38) is accepted.

## What it does

- Drops every row with `is_upcast`: the levels after the deepest one of a full
  cast in one record, and the upcast records of a cast split over records.
- Renumbers `observation_no` `1..N`, in row order, in every profile that lost
  rows. Other profiles are untouched.
- Removes the mark columns (with `src_direction`), so the output has the
  merge's usual schema. The `direction` column itself stays.

## Where in the pipeline

After [`dropqc`](./dropqc.md) and [`filter`](./filter.md), and before
[`dropna`](./dropna.md) and [`markdup`](./markdup.md):

```
markpres -> concat convert -> dropqc -> filter -> droppres -> dropna -> markdup -> dedup
```

- `dropqc`, `filter` and `dropna` each drop whole profiles, so a cast is either
  whole or gone, and their order among themselves does not change the result.
- After `dropqc` and `filter`, the counts are those of the data that is kept:
  inside the region box, with usable time and position.
- Before `dropna`, because `dropna` judges a whole profile. A profile whose only
  salinity values are in its upcast has none once the upcast is dropped, and
  only a `dropna` after `droppres` sees that.
- Before `markdup`, so duplicates are compared without the upcasts.

## The report

With `--report <PREFIX>`, three tab-separated files count the casts in this
file, as `markpres --upcast-report` counts them over whole files:

| File | Content |
|------|---------|
| `<PREFIX>.summary.tsv` | One row: `n_one_record`, `n_split_records`, `n_up_only`, `n_kept_whole`, `n_records_dropped`, `n_levels_dropped`, `n_platforms`, `n_files`. The settings are not in the data; they are in `markpres`'s summary. |
| `<PREFIX>.profiles.tsv` | One row per cast, with the same columns as `markpres`'s. |
| `<PREFIX>.platforms.tsv` | The same counts by platform, with the first and last date. |

A cast is the group of records sharing `(filename, platform_code,
profile_timestamp, longitude, latitude)`; its records are told apart by
`src_profile_no` and put back in stored order by `src_observation_no`, so the
rise of the upcast is measured as `markpres` measured it. Levels are the rows
this file holds: rows without a pressure, dropped by the merge by default, are
not counted.

## Examples

```bash
# Drop the marked upcasts and count the casts
ctddump droppres --report report/clean/droppres/nrt_mo_gl \
  output/clean/filter/nrt_mo_gl.parquet output/clean/droppres/nrt_mo_gl.parquet
```

Three streaming passes over the file (`CTDDUMP_CHUNK_ROWS` rows at a time) keep
memory bounded: the first finds the profiles that lose rows and the casts, the
second (with `--report`) reads the rows of those casts, the third copies the
kept rows.
