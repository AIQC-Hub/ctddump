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
`upcast_outcome`, `is_upcast`, and from 0.43 `src_part`), and the merge kept each upcast `markpres`
separated as a profile of its own. A file without them is accepted in keep mode
(with a note): only the tests on the sorted profile run, and no cast is
counted. A file marked by 0.38 to 0.40 has no `src_pass`: the stored-order test
is skipped. A file that already has `cast_pass` is refused.

## The mark

Four columns are added after `direction` (at the end when there is none), and
`markpres`'s columns are removed but for `src_profile_no` and
`src_observation_no` (kept from 0.42 on):

| Column | Type | Values |
|--------|------|--------|
| `cast_pass` | `String` | `down`: a downcast, or a profile with no sign of a second pass. `up`: an upcast. `mixed`: two or more passes in one profile. The same on every row of a profile. |
| `mixed_by` | `String` | For `mixed`: the tests that found it, in the order `stored`, `repeat`, `zigzag`, `branches`, `dense`, joined by `+` (for example `repeat+zigzag` or `branches+dense`). `""` otherwise. |
| `pass_severity` | `String` | Whether a user can tell the profile's passes apart from the file (0.42 on): `error` for every `mixed` profile, `warning`, or `""`. |
| `pass_reason` | `String` | Why, as codes joined by `+`: for errors `no_variable`, `fill`, `unknown`, `one_mark`, `several_marks`; for warnings `several_marks`, `against_order`, `up_unmarked`. `""` with no severity. See [Passes the marks do not describe](../output-schema.md#passes-the-marks-do-not-describe). |

From 0.43, thirteen per-profile facts follow `pass_reason`, the same on every
row of a profile, null where they cannot be measured: `temp_resolution`,
`psal_resolution`, `n_pres`, `pres_density`, `pres_density_ratio`,
`pres_irregularity`, `pres_source`, and the `branches` measures
(`branches_temp_sep`, `branches_temp_ratio`, `branches_temp_switch`, the same
for `psal`). They show how close a profile came to a mark; see the
[output schema](../output-schema.md) for each.

The two source columns stay, so the stored order of every record can be
rebuilt from the cleaned data (sort by `filename`, `src_profile_no`,
`src_observation_no`):

| Column | Type | Values |
|--------|------|--------|
| `src_profile_no` | `u32` | The record's `profile_no` in the per-file Parquet, before the merge renumbered it. |
| `src_observation_no` | `u32` | The level's position in that record as the source file stores it. |

A record that `markpres` split into a downcast and an upcast keeps its own
numbers in both profiles: the downcast holds levels 1 to k of the record and
the upcast k+1 to n. `upcast_outcome`, `is_upcast`, `src_direction`,
`src_pass` and `src_part` are removed. A file not marked by `markpres` has neither column.

A profile is `up` when all its rows are upcast rows (`src_pass = up`), and
`mixed` when any test finds it, whatever else it is. Mixed profiles are kept
whole and only marked: sorting them by pressure does not make a valid profile,
so nothing is re-sorted or split here.

The severity says what the file tells a user about the passes. A `DIRECTION`
mark is one letter per record, so it cannot describe a record holding two
passes: every `mixed` profile is an `error`, and the reason says how the file
marks it (no direction variable, fill value, `U`, one `A` or `D` for several
passes, several marks). A `down` or `up` profile is a `warning` when its marks
mislead: several marks on one profile, a `down` profile marked `A` or an `up`
profile marked `D`, or an `up` profile with no `A` or `D`. `markpass` tells a
missing variable from a fill cell by `direction`: null for the first, `""` for
the second (from 0.42; data converted before has `""` for both, read as fill).

## The five tests

| Test | Where | Rule |
|------|-------|------|
| `stored` | `markpres`, on each record's stored order | The pressures are cut at every turn where they go back by at least `max(0.5 × range, 5 dbar)`; a stretch between turns is a pass when it has at least 5 levels (`markpres`'s `--min-upcast-rise`, `--min-upcast-dbar`, `--min-upcast-levels`). Two or more passes mark the record, except a downcast followed by an upcast, which is a full cast that `markpres` separates. Also a cast kept whole (see below). |
| `repeat` | here, on the sorted profile | A level whose pressure equals the previous level's and whose temperature differs from it by at least 0.01 °C. Marked when such levels are at least 10% of the levels with a temperature, and at least 5. Not run on `up` profiles (see below). |
| `zigzag` | here, on the sorted profile | Two passes on different pressure levels, sorted together: each level sits off the pressure interpolation between its neighbours, by turns on either side. A run of such levels (offset at least 0.02, and at least twice the data's resolution, and not a ripple on a steep gradient) whose offsets alternate in sign, at least 10 levels long, and smooth within each pass (the median offset against the levels two away at most 0.5 of the median offset): marked. Run on temperature and on salinity apart. |
| `branches` | here, on the sorted profile | Two passes in any interleave (one level of each by turns, or one of one pass for two or three of the other): the levels lie on an upper and a lower branch. Around each level, a straight line is fitted to the 7 levels against pressure; the level goes to the upper or lower branch by its side of the midpoint between the largest and smallest offset from that line. In a window of 40 levels (every 10 levels; the whole profile when shorter, from 15 levels): the branches at least 0.02 apart (and twice the data's resolution), each smooth on its own (the median offset of a branch level from the interpolation between its two branch neighbours at most 0.1 of the separation), and at least 45% of the steps changing branch: marked. Branches closer than 4 steps of the data's resolution are marked only when the pressure steps are irregular too (at least 0.4, measured as for `dense`; from 0.43). Run on temperature and on salinity apart. Not run on `up` profiles. |
| `dense` | here, over the whole file | Three or more passes binned together, on pressures close to each other: about twice as many levels as the platform's casts, on irregular steps. A profile with at least 40 distinct pressures, at least 1.5 times its platform's median density (distinct pressures per dbar), and steps whose irregularity (the median, over windows of 20 steps, of the steps' coefficient of variation) is at least 0.5: marked. The median is over the platform's `down` profiles in this file (after the other tests) with at least 20 distinct pressures over at least 5 dbar; a platform with fewer than 20 such profiles is not tested. Not run on `up` profiles, nor on `SHIP` (a catch-all code, whose profiles come from many ships; `--dense-skip`). |

The `zigzag` test cannot see passes closer than 0.02 apart, nor data at 0.1 °C
resolution, and finds almost every merge whose passes differ by 0.05 or more,
as long as they alternate level by level for 10 levels or more.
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
on every profile. `branches` and `dense` leave `up` profiles alone for the same
reason: run on them, `branches` marked about 350 glider climbs per
Mediterranean product.

### Why `branches` and `dense` (0.42)

nrtqc-diff found merged passes that 0.41 marked `down`, labelled by eye in
`handoff_ctddump_review_labels.tsv`. Three kinds pass the `zigzag` test:

- **Uneven passes**, one with about twice the levels of the other, so the
  sorted values go high, low, low, and no strict alternation is longer than a
  few levels (LCLJ:318, Arctic NRT regional).
- **Even merges in short profiles**, whose alternation runs for 3 to 9 levels,
  under the 10 the test needs (58C7:369, JWXY:272, RIB1510005:40).
- **Dense merges** of three or more passes, whose values lie 0.01 to 0.03
  apart, one to three steps of the data's resolution, about 5 levels per dbar
  where the platform's casts have about 2 (LCLJ:1188, 58C7:138).

The first two lie on two smooth curves however the passes interleave, which
`branches` measures. The third cannot be told from noise by its values alone.
`dense` finds it by its pressures: a cast steps down a regular grid
(irregularity 0.2 to 0.4 with heave, near 0 when binned), and several passes
merged step irregularly (0.55 to 0.99 on the labelled LCLJ and 58C7 profiles).
Density alone is not enough: platforms that store some casts in finer bins than
others (TFEA, SHIP, OYTJ) would be marked by the thousand, but their steps are
regular. Only distinct pressures count, as repeated pressures are the `repeat`
test's, and a profile stored with every pressure twice is not denser.

`branches` fits a line before the midpoint so that a smooth cast with uneven
steps in a gradient, or one interpolated onto a 1 dbar grid (straight between
kinks), has no branches; the midpoint, unlike a mean, does not lean to the pass
with more levels. Splitting at the midpoint of the values alone marked about
1,000 more profiles in Arctic NRT GL, most of them interpolated (DBFP, DBLK,
DESI, OHLV, TFEA).

Both tests use only the values and pressures in the file, never QC flags.
`dense` is the one test whose answer depends on other profiles: the same
profile can be marked in one file and not in a subset of it.

| Option | Default | Test |
|--------|---------|------|
| `--repeat-min-share` | `0.1` | `repeat`: share of the levels |
| `--repeat-min-levels` | `5` | `repeat`: levels |
| `--repeat-min-diff` | `0.01` | `repeat`: temperature difference, °C |
| `--repeat-up` | off | `repeat`: run on `up` profiles too |
| `--zigzag-min-offset` | `0.02` | `zigzag`: offset `a`, for temperature and salinity alike |
| `--zigzag-min-run` | `10` | `zigzag`: levels in a run `m` |
| `--zigzag-max-smoothness` | `0.5` | `zigzag`: smoothness `c` |
| `--branches-trend-levels` | `7` | `branches`: levels in the running window that splits the branches |
| `--branches-window` | `40` | `branches`: levels in a window |
| `--branches-step` | `10` | `branches`: levels between window starts |
| `--branches-min-levels` | `15` | `branches`: fewest levels for the test to run |
| `--branches-min-sep` | `0.02` | `branches`: separation, for temperature and salinity alike |
| `--branches-max-ratio` | `0.1` | `branches`: roughness over separation |
| `--branches-close-steps` | `4` | `branches`: separation, in steps of the resolution, below which the branches are close |
| `--branches-close-irregularity` | `0.4` | `branches`: irregularity of the pressure steps close branches need |
| `--branches-min-switch` | `0.45` | `branches`: share of steps that change branch |
| `--dense-min-ratio` | `1.5` | `dense`: density over the platform's median |
| `--dense-min-irregularity` | `0.5` | `dense`: irregularity of the pressure steps |
| `--dense-min-levels` | `40` | `dense`: distinct pressures |
| `--dense-min-profiles` | `20` | `dense`: profiles in a platform's median |
| `--dense-skip` | `SHIP` | `dense`: platform codes not tested, comma separated (`''` for none) |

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
| `<PREFIX>.summary.tsv` | One row: the mode and the test settings (`repeat_up` is `true` with `--repeat-up`), then `n_profiles`, `n_down`, `n_up`, `n_mixed`, `n_stored`, `n_repeat`, `n_zigzag`, `n_branches`, `n_dense` (profiles each test found; a profile can count under several) and `n_platforms`, then the profiles by severity and reason (`n_error`, `n_warning`, `n_error_no_variable`, `n_error_fill`, `n_error_unknown`, `n_error_one_mark`, `n_error_several_marks`, `n_warning_several_marks`, `n_warning_against_order`, `n_warning_up_unmarked`; a profile can have several reasons) and the platforms with at least one such profile (the same names with `platforms_` for `n_`). |
| `<PREFIX>.platforms.tsv` | The same counts by platform, with `n_density_base` (the profiles in the platform's median density) and `density_median` (empty when there are fewer than `--dense-min-profiles`), and the counts by severity and reason. |
| `<PREFIX>.profiles.tsv` | One row per `up` or `mixed` profile and per warned `down` profile: `platform_code`, `profile_no`, `profile_timestamp`, `longitude`, `latitude`, `cast_pass`, `mixed_by`, `pass_severity`, `pass_reason`, `n_obs`, `pres_min`, `pres_max`, `filename` and `src_profile_no` (its source files and records), `direction` (the marks on its rows, comma-separated: `A`, `D`, `U`, `fill`, `none`), `n_temp` and `n_repeat` (test 2; counted on `up` profiles too), and for test 3 per variable the run length and its smoothness (`zigzag_temp_run`, `zigzag_temp_smoothness`, `zigzag_psal_run`, `zigzag_psal_smoothness`: the longest qualifying run, else the longest run), for test 4 per variable the reported window's separation, roughness ratio and branch-change share (`branches_temp_sep`, `branches_temp_ratio`, `branches_temp_switch`, and the same for `psal`: the qualifying window with the smallest ratio, else the window with the smallest ratio; empty on `up` profiles and short ones), and for test 5 `n_pres` (distinct pressures), `density`, `density_ratio` (over the platform's median; empty without one) and `gap_irregularity`. |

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
memory bounded: the first runs tests 1 to 4 on every profile (one profile's
levels in memory at a time) and keeps a few numbers per profile for test 5,
which is decided once the file is read; the second (with `--report`) reads the
rows of the casts; the third copies the rows with the marks. On the 2026 data,
the largest product (Arctic CORA, 483,000 profiles) takes under 1 GB.
