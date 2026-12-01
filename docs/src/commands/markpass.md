# `markpass`

Mark every profile of a merged file as a downcast, an upcast, or mixed (two or
more passes of a cast in one profile), and count the full casts. With
`--upcast drop`, drop the upcasts first, as ctddump 0.38 to 0.40 did.

```
ctddump markpass [--upcast keep|drop] [--report <PREFIX>] [--pass-report <PREFIX>]
                 [test settings] <src> <dest>
ctddump droppres [--report <PREFIX>] [--pass-report <PREFIX>] [test settings] <src> <dest>
```

`droppres` is `markpass --upcast drop`, kept under its old name.

`<src>` is a merged Parquet file built from per-file Parquet that went through
[`markpres`](./markpres.md). Its rows carry `markpres`'s columns
(`src_profile_no`, `src_observation_no`, `src_direction`, `src_pass`,
`upcast_outcome`, `is_upcast`), and the merge kept each upcast `markpres`
separated as a profile of its own. A file without them is accepted in keep mode
(with a note): only the tests on the sorted profile run, and no cast is
counted. A file marked by 0.38 to 0.40 has no `src_pass`: the stored-order test
is skipped. A file that already has `cast_pass` is refused.

## The mark

Two columns are added after `direction` (at the end when there is none), and
`markpres`'s columns are removed:

| Column | Type | Values |
|--------|------|--------|
| `cast_pass` | `String` | `down`: a downcast, or a profile with no sign of a second pass. `up`: an upcast. `mixed`: two or more passes in one profile. The same on every row of a profile. |
| `mixed_by` | `String` | For `mixed`: the tests that found it, in the order `stored`, `repeat`, `zigzag`, joined by `+` (for example `repeat+zigzag`). `""` otherwise. |

A profile is `up` when all its rows are upcast rows (`src_pass = up`), and
`mixed` when any test finds it, whatever else it is. Mixed profiles are kept
whole and only marked: sorting them by pressure does not make a valid profile,
so nothing is re-sorted or split here.

## The three tests

| Test | Where | Rule |
|------|-------|------|
| `stored` | `markpres`, on each record's stored order | The pressures are cut at every turn where they go back by at least `max(0.5 × range, 5 dbar)`; a stretch between turns is a pass when it has at least 5 levels (`markpres`'s `--min-upcast-rise`, `--min-upcast-dbar`, `--min-upcast-levels`). Two or more passes mark the record, except a downcast followed by an upcast, which is a full cast that `markpres` separates. Also a cast kept whole (see below). |
| `repeat` | here, on the sorted profile | A level whose pressure equals the previous level's and whose temperature differs from it by at least 0.01 °C. Marked when such levels are at least 10% of the levels with a temperature, and at least 5. Not run on `up` profiles (see below). |
| `zigzag` | here, on the sorted profile | Two passes on different pressure levels, sorted together: each level sits off the pressure interpolation between its neighbours, by turns on either side. A run of such levels (offset at least 0.02, and at least twice the data's resolution, and not a ripple on a steep gradient) whose offsets alternate in sign, at least 10 levels long, and smooth within each pass (the median offset against the levels two away at most 0.5 of the median offset): marked. Run on temperature and on salinity apart. |

The `zigzag` test cannot see passes closer than 0.02 apart, nor data at 0.1 °C
resolution, and finds almost every merge whose passes differ by 0.05 or more.
Its settings, and those of `repeat`, come from a merge test in nrtqc-diff (its
`handoff_ctddump_mixed_passes.md`, A20), which found a setting that marks 0.3%
of real profiles stored in order, and never a smooth profile merged with
itself. The tests take the levels with a finite pressure and a finite value of
the variable, in row order, which the merge sorted by pressure.

The `repeat` test is not run on `up` profiles: an upcast is one stored pass,
which the `stored` test has already looked at, and gliders sample their climbs
so densely that neighbouring levels share a pressure. On the 2026 data, the
upcasts of the Mediterranean gliders FMCY, FGTO and FNCM (about 1,300 per
product) have levels 0.2 to 0.3 dbar apart against 0.7 to 0.8 on their dives,
with pressures stored to 0.1 dbar: 15 to 19% of their levels repeat a
pressure, against 1 to 2% on their dives, with the same temperature
differences (0.02 °C). `--repeat-up` runs the test on them too. `zigzag` runs
on every profile.

| Option | Default | Test |
|--------|---------|------|
| `--repeat-min-share` | `0.1` | `repeat`: share of the levels |
| `--repeat-min-levels` | `5` | `repeat`: levels |
| `--repeat-min-diff` | `0.01` | `repeat`: temperature difference, °C |
| `--repeat-up` | off | `repeat`: run on `up` profiles too |
| `--zigzag-min-offset` | `0.02` | `zigzag`: offset `a`, for temperature and salinity alike |
| `--zigzag-min-run` | `10` | `zigzag`: levels in a run `m` |
| `--zigzag-max-smoothness` | `0.5` | `zigzag`: smoothness `c` |

## Upcasts: keep or drop

`markpres` finds the full down-and-up casts in the stored order and marks their
upcasts; the merge keeps each upcast apart, as a profile of its own with the
same platform, time and position as its downcast (numbered right after it).

- `--upcast keep` *(default)*: the upcast profiles are kept and marked `up`.
  Nothing is dropped.
- `--upcast drop`: every row with `is_upcast` is dropped, as in 0.38 to 0.40:
  the levels after the deepest one of a cast in one record, the upcast records
  of a cast split over records, and the `A` records of a cast split by the
  direction marks. `observation_no` is renumbered in any profile that lost only
  some rows. With `markpres --no-direction-split`, the data is that of 0.40,
  with the two mark columns added (`profile_no` can differ, as the dropped
  upcasts were numbered).

A cast stays whole, and is marked `mixed` by `stored`, when one of its passes
would be left without the temperature or salinity the other has: `dropna` would
drop that part, which the merged profile kept. In drop mode, only the casts
0.38 kept whole (temperature or salinity only in the upcast) stay whole; the
others lose their upcast and are a plain `down`.

## Where in the pipeline

After [`dropqc`](./dropqc.md) and [`filter`](./filter.md), and before
[`dropna`](./dropna.md) and [`markdup`](./markdup.md):

```
markpres -> concat convert -> dropqc -> filter -> markpass -> dropna -> markdup -> dedup
```

- `dropqc`, `filter` and `dropna` each drop whole profiles, so a cast is either
  whole or gone, and their order among themselves does not change the result.
- After `dropqc` and `filter`, the counts are those of the data that is kept:
  inside the region box, with usable time and position.
- Before `dropna`, because in drop mode `dropna` must judge a profile without
  its upcast.
- Before `markdup`: [`markdup`](./markdup.md) and [`dedup`](./dedup.md) key an
  `up` profile apart from the others, so a downcast and its own upcast are
  never duplicates of each other.

The rows of a profile must be contiguous, as `concat convert` writes them and
the row filters keep them; otherwise the file is refused.

## The reports

With `--pass-report <PREFIX>`, the marks:

| File | Content |
|------|---------|
| `<PREFIX>.summary.tsv` | One row: the mode and the test settings (`repeat_up` is `true` with `--repeat-up`), then `n_profiles`, `n_down`, `n_up`, `n_mixed`, `n_stored`, `n_repeat`, `n_zigzag` (profiles each test found; a profile can count under several) and `n_platforms`. |
| `<PREFIX>.platforms.tsv` | The same counts by platform. |
| `<PREFIX>.profiles.tsv` | One row per `up` or `mixed` profile: `platform_code`, `profile_no`, `profile_timestamp`, `longitude`, `latitude`, `cast_pass`, `mixed_by`, `n_obs`, `pres_min`, `pres_max`, `filename` and `src_profile_no` (its source files and records), `direction` (the records' marks), `n_temp` and `n_repeat` (test 2; counted on `up` profiles too), and for test 3 per variable the run length and its smoothness (`zigzag_temp_run`, `zigzag_temp_smoothness`, `zigzag_psal_run`, `zigzag_psal_smoothness`: the longest qualifying run, else the longest run). |

`profile_no` is the merged file's, which `dropna`, `markdup` and `dedup` keep;
since a downcast and its upcast share platform, time and position, a profile
is identified by `(platform_code, profile_no)`, not by time and position.

With `--report <PREFIX>`, the full casts in this file, as
`markpres --upcast-report` counts them over whole files:

| File | Content |
|------|---------|
| `<PREFIX>.summary.tsv` | One row: `n_one_record`, `n_split_records`, `n_up_only`, `n_kept_whole`, `n_records_dropped`, `n_levels_dropped`, `n_platforms`, `n_files`, `n_split_by_mark`. "Dropped" counts the upcast records and levels, dropped or kept apart. The settings are in `markpres`'s summary. |
| `<PREFIX>.profiles.tsv` | One row per cast, with the same columns as `markpres`'s. |
| `<PREFIX>.platforms.tsv` | The same counts by platform, with the first and last date. |

A cast is the group of records sharing `(filename, platform_code,
profile_timestamp, longitude, latitude)`; its records are told apart by
`src_profile_no` and put back in stored order by `src_observation_no`, so the
rise of the upcast is measured as `markpres` measured it. Levels are the rows
this file holds.

## Examples

```bash
# Mark the profiles, keep the upcasts, and write both reports
ctddump markpass --pass-report report/clean/markpass/nrt_mo_gl \
  --report report/clean/markpass/nrt_mo_gl.casts \
  output/clean/filter/nrt_mo_gl.parquet output/clean/markpass/nrt_mo_gl.parquet

# As 0.38 to 0.40: drop the upcasts
ctddump markpass --upcast drop output/clean/filter/nrt_mo_gl.parquet out.parquet
```

Three streaming passes over the file (`CTDDUMP_CHUNK_ROWS` rows at a time) keep
memory bounded: the first decides every profile (one profile's levels in
memory at a time), the second (with `--report`) reads the rows of the casts,
the third copies the rows with the marks.
