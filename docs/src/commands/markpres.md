# `markpres`

Check the **pressure order** of per-file Parquet, **mark the upcasts** of
full down-and-up CTD casts so that the merge keeps them apart, and **mark the
records that hold two or more passes** in their stored order, for
[`markpass`](./markpass.md).

```
ctddump markpres [OPTIONS] <src> [dest]
ctddump upcast-recount [OPTIONS] <measures_tsv> <prefix>
```

`<src>` is a directory of Parquet files, read the same way as by
[`concat convert`](./concat.md), or a single Parquet file. `<dest>` is where the
marked copy goes: a directory, where each file keeps its path relative to
`<src>`, or a file when `<src>` is one. Without `<dest>`, only the reports are
written. `<dest>` must not be inside `<src>`.

## When to run it

Run it on the per-file Parquet written by [`batch convert`](./batch.md),
**before** [`concat convert`](./concat.md) merges them. The merge sorts every
profile by increasing pressure (see
[Row order and numbering](../output-schema.md#row-order-and-numbering)), so
afterwards the stored order can no longer be checked, and a full cast can no
longer be told from its stored order. Before the merge, rows are still in the
source file's order and `observation_no` is the level index in the file.

```bash
ctddump markpres --order-report report/convert/checkpres/nrt_mo_gl \
  --upcast-report report/convert/upcast/nrt_mo_gl \
  output/convert/mo/gl output/convert/marked/mo/gl
ctddump concat convert output/convert/marked/mo/gl output/convert/nrt_mo_gl.parquet
# ... dropqc, filter ...
ctddump markpass --pass-report report/clean/markpass/nrt_mo_gl \
  --report report/clean/markpass/nrt_mo_gl.casts \
  output/clean/filter/nrt_mo_gl.parquet output/clean/markpass/nrt_mo_gl.parquet
# ... dropna, markdup, dedup ...
```

## Full casts: mark the upcast

A full CTD cast goes down to depth and comes back up to the surface. Sorting
both passes by pressure would interleave them: every pressure would hold one
value from the way down and one from the way up, and any test that compares
neighbouring levels would compare the two passes. So the two passes are kept
apart. `markpres` finds the casts and marks every level of the upcast
(`src_pass = up`); the merge keeps the marked levels apart, as a profile of
their own; `markpass` marks it `up` after the QC and region filters (or drops
it, with `--upcast drop`, as 0.38 to 0.40 did), so its counts are those of the
data that is kept.

The check reads each source **record** (one `profile_no` of one file) in its
stored order, using only levels with a pressure. Let `k` be its deepest level.
The **rise** is how far the levels after `k` come back up (`pres_max` minus the
shallowest of them), the **descent** how far the levels before `k` go down to it.
With the defaults, a pass needs at least 5 levels and must span at least half of
the record's pressure range (`pres_max - pres_min`) and at least 5 dbar. The
floor in dbar keeps a shallow record that steps back a metre or two, from ship
heave, from counting as a cast just because its span is small:

- **A full cast in one record**: the levels before `k` form a downcast and the
  levels after `k` an upcast. Every stored row after `k` is marked (`trimmed`).
- **A cast split over records**: records of the same file, platform, time and
  position (the records the merge joins into one profile), where at least one is
  a downcast (deepest level at or near its end, no upcast after it) and at least
  one an upcast (deepest level at or near its start, no downcast before it). The
  upcast records are marked whole (`dropped`); the downcast records are kept
  (`kept_down`).
- **Upcast records only**: kept and sorted, since they are the only copy, and
  counted (`kept_up_only`); the profile is an upcast.
- **A cast split by the direction marks**: a group the pressures leave alone
  (none of its records is a full cast, a downcast and an upcast) that holds a
  record marked `D` and a record marked `A`, as when the upcast was sorted by
  depth at the source. The `A` records are the upcast (`mark_up`), the `D`
  records the downcast (`mark_down`). Not split when either part would be left
  without the temperature or salinity the other has, nor with
  `--no-direction-split`.
- **A cast whose upcast holds the only temperature or salinity**: a full cast
  in one record or split over records, where temperature, or salinity, has
  valid values in the levels to drop and none in the levels kept. Dropping the
  upcast would leave the profile without that variable, and
  [`dropna`](./dropna.md) would then drop the whole profile, so the cast is
  kept whole and sorted, both passes together, and counted (`kept_whole`).
  Only levels with a pressure count, since the merge drops the others. The
  same goes, when the upcast is kept apart, for an upcast that would have none
  of a variable the downcast has (`src_pass = whole`): `markpass` marks such
  casts `mixed`.
- **Everything else** is sorted as before (`sorted`): records stored bottom up,
  small steps back from ship heave, a single stray level, and short records
  whose deepest level has too few levels on either side to tell.

An upcast keeps every variable with its QC flags and data mode, and the
profile's time and position; dropped (with `markpass --upcast drop`), it goes
whole.

### Two or more passes in the stored order

The same stored order shows a record that holds more than a downcast and an
upcast: two downcasts one after the other (DBFP:2910, down to 1,706 dbar, back
to the surface, down to 1,843 dbar), an upcast then a downcast, or a yo-yo.
The pressures are cut at every turn where they go back by at least
`max(R × range, D)` (`--min-upcast-rise`, `--min-upcast-dbar`), and a stretch
between turns is a **pass** when it has at least `--min-upcast-levels` levels.
A record with two or more passes, other than a downcast followed by an upcast,
is marked `src_pass = mixed` on every row and not separated: `markpass` marks
its profile `mixed` by `stored`. A short reversal (heave, a stray surface
level, the one or two levels of a jump back) separates passes but is not one,
so it marks nothing. The records are listed in `<prefix>.passes.tsv`.

### The same cast stored again

Records of one file with the same platform, time and position are joined into
one profile by the merge. Some of them are not parts of one cast but the same
cast stored again: the same levels, or levels shifted a few tenths of a dbar,
or stretched about 1% (depth stored as pressure). Joined, such copies look
like two passes. From 0.43, `markpres` keeps them apart.

The records of such a group are taken one by one, those with both
temperature and salinity first and otherwise in stored order, the upcast rows
apart from the others. A record joins the first part whose records it does not
overlap in pressure (touching at one level is allowed; the same range counts
as overlapping), else it starts a new part. Every row gets its record's part
in `src_part`: `0` for the first, `1`, `2`, ... for the copies. The merge
makes each copy a profile of its own (see
[Row order and numbering](../output-schema.md#row-order-and-numbering)), and
[`markdup`](./markdup.md) links them as duplicates (`copy` for a copy with the
same values, `record` otherwise); [`dedup`](./dedup.md) drops only the copies.

The first part keeps the profile's number, and is a complete record when the
group has one.
One exception keeps a group joined: when no part would hold every variable the
group has (a temperature record and a salinity record of one cast), since
`dropna` would drop them all. A copy with less (only the pressures, or only the
temperature) is split off; `dropna` may drop it, and the complete part keeps
the data. `--no-split-records` joins every record, as before 0.43.

### Direction marks: the producer's claim

Some files say themselves which way each record was taken: the per-record
`DIRECTION` variable, read by `convert` into the
[`direction`](../output-schema.md#direction) column (`A` ascending, `D`
descending, `U` unknown, `""` a fill cell, null no variable). The decision above uses the stored
pressures, and the mark only where the pressures cannot tell the passes apart
(a cast split by the direction marks). The mark is carried into the marked copy
(`src_direction`) and written beside the pressures in both reports, so the
two can be compared: the Mediterranean global product, for one, stores each
split cast as a `D` downcast record and an `A` upcast record, but also marks
some single downcast records `A`.

### Reading the direction report

`<prefix>.direction.tsv` (see [The upcast report](#the-upcast-report)) puts
the producer's mark beside what the pressures show. Some things to keep in
mind when reading it:

- **What a record is.** One profile of one source file, before the merge
  joins records of one time and position. A cast split over a downcast
  record and an upcast record is two records here, one profile after the
  merge.
- **Two views of the pressures.** `stored` is the plain rule a reader would
  apply by eye: the last pressure against the first. `class` is `markpres`'s
  view at the settings used: `full` (a downcast and an upcast in one
  record), `down`, `up`, or `neither` (too short, flat, or too few levels on
  either side to tell). They agree on most records; `class` also sees full
  casts, which `stored` calls `down` or `up` by where they end.
- **Whole files.** The counts are of every record of every file, before the
  QC and region filters. A global NRT file that feeds several regional
  products is counted in each.
- **The mark is the producer's claim.** In the Copernicus products seen so
  far, `D` records are almost always stored going down, but many `A`
  records are too: some platforms mark single downcasts `A`. This is why
  ctddump lets the pressures decide, and the marks only split a group that
  holds both a `D` and an `A` record. The summary pages show the
  counts per product and per platform (see
  [`report summary`](./report.md) and `report upcast`).

### The marked copy

Each file is copied with seven extra columns, which `concat convert` carries
through the merge and `markpass` removes:

| Column | Type | Meaning |
|--------|------|---------|
| `src_profile_no` | `u32` | the record's `profile_no` in the source file |
| `src_observation_no` | `u32` | the level's `observation_no` in the source file: its stored order |
| `src_direction` | `String` | the record's direction mark (its `direction`): `A`, `D`, `U`, `""` for a fill cell, or null when the file has no direction variable |
| `src_pass` | `String` | the row's pass: `down`, `up` (the merge keeps these rows apart, as a profile of their own), `mixed` (two or more passes in the record) or `whole` (a full cast kept whole) |
| `upcast_outcome` | `String` | the record's outcome: `trimmed`, `dropped`, `kept_down`, `kept_up_only`, `kept_whole`, `mark_up`, `mark_down` or `sorted` (`trimmed` and `dropped` name what `markpass --upcast drop` does) |
| `is_upcast` | `bool` | `true` for a level of a separated upcast |
| `src_part` | `u32` | `0`, or which copy of its group the record is (see [The same cast stored again](#the-same-cast-stored-again)); 0.43 on |

The merge renumbers `profile_no` and `observation_no`, but the two `src_`
columns keep the source values, so the stored order of any record can be
rebuilt from the merged or cleaned file (sort by `filename`, `src_profile_no`,
`src_observation_no`): `markpass` keeps these two columns (from 0.42) and
removes the other five. A file that already has these columns is refused.

## Options

| Option | Default | Meaning |
|--------|---------|---------|
| `--pattern <GLOB>` | `*.parquet` | Filename glob used when `<src>` is a directory |
| `-t, --threads <N>` | all cores | Number of files processed in parallel; the outputs are the same for any value |
| `--upcast drop\|keep` | `drop` | `drop` finds the full casts and marks their upcasts (what happens to them is `markpass`'s `--upcast`); `keep` finds none, so both passes are kept and sorted together, as in ctddump 0.37.2, and only marked (records that overlap in pressure are still kept apart, unless `--no-split-records`) |
| `--no-direction-split` | off | Do not split a group of `D` and `A` records by the marks |
| `--no-split-records` | off | Join records of one time and position that overlap in pressure, as before 0.43 |
| `--min-upcast-levels <N>` | `5` | Fewest levels a pass needs to count as a downcast or an upcast |
| `--min-upcast-rise <FRACTION>` | `0.5` | Smallest rise of an upcast (and descent of a downcast), as a fraction of the record's pressure range |
| `--min-upcast-dbar <DBAR>` | `5` | Smallest rise of an upcast (and descent of a downcast), in dbar |
| `--order-report <PREFIX>` | none | Write the pressure-order report (below) |
| `--upcast-report <PREFIX>` | none | Write the casts marked and the records looked at (below) |
| `--min-drop <DBAR>` | `0` | Order report: ignore decreases no larger than this, for sensor noise |
| `--pres-qc <FLAGS>` | every pressure | Order report: use only pressures whose `pres_qc` is one of these flags, e.g. `1,2` |

At least one of `<dest>`, `--order-report` and `--upcast-report` is needed.

## The order report

- A **profile** is one `(filename, platform_code, profile_no)`. A file may hold
  many profiles and many platforms; each profile is checked on its own.
- Within a profile, each observation that has a pressure is compared with the
  previous observation that had one. Missing pressures are skipped.
- A **decrease** is a step to a lower pressure. A repeated pressure is not a
  decrease.
- A profile with no usable pressure at all has nothing to check. It is left out
  of the counts and reported only as `n_no_pres`, so the counts match the
  profiles `concat convert` keeps (it drops observations without pressure).
- A profile with at least one decrease is reported, as one of two kinds:

| Kind | Meaning |
|------|---------|
| `reversed` | Pressure never goes up: the profile is stored from the bottom up. Sorting by pressure turns it the right way round. |
| `non_monotonic` | Pressure goes both up and down: loops, spikes, full casts, or levels stored out of order. These are the profiles to look at. |

Three tab-separated files, named after the prefix:

1. **`<prefix>.profiles.tsv`**: one row per reported profile, sorted by
   platform and time.

   | Column | Meaning |
   |--------|---------|
   | `filename`, `platform_code`, `profile_no` | the profile, as in the per-file Parquet |
   | `profile_timestamp`, `profile_time`, `longitude`, `latitude` | when and where; with `platform_code`, these also find the profile after the merge |
   | `kind` | `reversed` or `non_monotonic` |
   | `direction` | the profile's direction mark (`A`, `D`, `U`, `fill` for a fill cell, `none` when the file has no direction variable), so a profile stored bottom up and marked `A` can be told from one marked `D` |
   | `n_obs`, `n_pres` | observations, and observations with a pressure used by the check |
   | `n_decreases` | number of decreasing steps |
   | `first_decrease_obs` | `observation_no` where the pressure first drops |
   | `max_decrease` | largest drop, in dbar |
   | `pres_first`, `pres_last`, `pres_min`, `pres_max` | pressure range, in dbar |
   | `pres_conv` | `1` when some pressure in the profile was derived from depth |

2. **`<prefix>.platforms.tsv`**: one row per platform with at least one
   reported profile: `platform_code, n_files, n_profiles, n_bad_profiles,
   pct_bad, n_reversed, n_non_monotonic, first_date, last_date`. The dates are
   those of its first and last reported profile.

3. **`<prefix>.summary.tsv`**: one row for the whole source: `n_files,
   n_platforms, n_profiles, n_no_pres, n_bad_profiles, pct_bad, n_reversed,
   n_non_monotonic, n_bad_platforms, n_bad_files`. `n_profiles` and
   `n_platforms` count only what was checked; `n_no_pres` is the number of
   profiles without any usable pressure.

## The upcast report

Seven tab-separated files, named after the prefix, over whole files (before any
region or QC filter; [`markpass`](./markpass.md) counts the casts that are kept):

| File | Content |
|------|---------|
| `<prefix>.summary.tsv` | One row: the settings (`upcast`, `min_upcast_levels`, `min_upcast_rise`, `min_upcast_dbar`), then casts in one record, casts split over records, groups with upcast records only, casts kept whole, upcast records and levels marked, platforms and files, and casts split by the direction marks (`n_split_by_mark`). |
| `<prefix>.profiles.tsv` | One row per cast: `filename`, `platform_code`, `profile_no` (every record of the cast, comma-separated), `profile_no_dropped`, `profile_timestamp`, `longitude`, `latitude`, `case` (`one_record`, `split_records`, `up_only`, `kept_whole` or `split_by_mark`), `n_kept`, `n_dropped`, `pres_min_kept`, `pres_max_kept`, `pres_deepest`, and the upcast record's `rise_dbar` and `rise_share` (the trimmed record of a full cast, or the up record that rises most). |
| `<prefix>.platforms.tsv` | The same counts by platform, with the first and last date. |
| `<prefix>.measures.tsv` | One row per record the check looked at, including those it left alone: every record of a group in which some record has levels after its deepest (no other group can be handled, at any setting). A marked record outside those groups, such as a plain downcast marked `A`, is not listed here; `<prefix>.direction.tsv` counts every record. Columns: `filename`, `platform_code`, `profile_no`, `profile_timestamp`, `longitude`, `latitude`, `n_obs` (stored rows), `n_pres` (levels with a pressure), `pres_first`, `pres_last`, `pres_min`, `pres_max`, `deepest_index` (0-based, into the levels with a pressure), `n_after`, `descent_dbar`, `descent_share`, `rise_dbar`, `rise_share`, `class` (`full`, `down`, `up` or `neither`), `outcome`, `direction` (the record's mark: `A`, `D`, `U`, `fill` or `none`), then `pres_min_before` and `pres_min_after` (the shallowest level before and after the deepest, empty when there is none) and `n_rows_after` (stored rows after the deepest, the rows a trim marks), and `n_temp_down`, `n_temp_up`, `n_psal_down`, `n_psal_up` (levels with a pressure and a valid temperature or salinity, down to and including the deepest level, and after it). With these, the thresholds can be set in the gaps of the distributions, and `upcast-recount` can decide the records again at other settings. |
| `<prefix>.passes.tsv` | The records whose stored order holds two or more passes: `filename`, `platform_code`, `profile_no`, `profile_timestamp`, `longitude`, `latitude`, `n_pres`, `pres_min`, `pres_max`, `passes` (in stored order, e.g. `down,down`), `outcome`, `direction`. Written by `markpres` only. |
| `<prefix>.direction.tsv` | Every record (not only the measured ones), counted by `platform_code`, `direction` (the mark: `A`, `D`, `U`, `fill` for a fill cell, `none` when the file has no direction variable; before 0.42, empty for both), `stored` and `class`, one row per combination that occurs, with `n_records`. `stored` is the record's order by its first and last pressure: `down` when the last is deeper, `up` when it is shallower, `flat` when they are equal, `no_pres` without a pressure. `class` is as in the measures (`full`, `down`, `up`, `neither`), or `no_pres`. A record marked `A` but stored `down`, or marked `D` but stored `up`, is one where the mark and the pressures disagree. Written by `markpres` only (`upcast-recount` sees only the measured records). |
| `<prefix>.records.tsv` | One row per record of every group whose records overlap in pressure (0.43 on): `filename`, `platform_code`, `profile_timestamp`, `longitude`, `latitude`, `pass` (`up` for the rows of separated upcasts, `down` for the others), `profile_no` (in the source file), `part`, `n_pres`, `pres_min`, `pres_max`, and `case`: `split` (the records went to their parts) or `kept_joined` (kept in part 0 by the exception above). Written by `markpres` only. |
| `<prefix>.direction_files.tsv` | One row per source file and platform (0.42 on): `filename`, `platform_code`, `direction_variable` (`yes` when the file has a direction variable, `no` otherwise), `n_records`, and the records by mark, `n_a`, `n_d`, `n_u`, `n_fill`, `n_none`. Which files have the variable, and which records of those hold a fill cell. Written by `markpres` only. |

Levels count stored rows, including rows without a pressure; the merge drops
those by default, so `markpass` may count a few levels fewer for the same cast.

The output directories are created if needed. One-line summaries are printed to
standard error. Finding problems is not an error: the exit status is `0`. When
no file matches, or the directory does not exist, the command says so and
writes nothing.

## `upcast-recount`

Reads the `<prefix>.measures.tsv` of `markpres --upcast-report` and writes the
four upcast reports that `markpres` would write at other settings, without
reading the Parquet again. The measures do not depend on the settings, and the
TSV holds every record of every group that could be handled at some setting, so
the reports are the same, byte for byte, as `markpres` at those settings would
write. A recount takes seconds, which makes it the way to compare settings
(`convert_data.sh sweep` uses it).

| Option | Description |
|--------|-------------|
| `--min-upcast-levels <N>` | As for `markpres` (default `5`). |
| `--min-upcast-rise <FRACTION>` | As for `markpres` (default `0.5`). |
| `--min-upcast-dbar <DBAR>` | As for `markpres` (default `5`). |

The measures must come from ctddump 0.38 or later, which writes the
`pres_min_before`, `pres_min_after`, `n_rows_after` and `n_temp_*`/`n_psal_*`
columns; an older file is refused with a message saying so.

## Examples

```bash
# Check the order of a directory of converted files (reports only)
ctddump markpres --order-report reports/arctic ./parquet

# Ignore drops of 0.1 dbar or less, and pressures not flagged good
ctddump markpres --min-drop 0.1 --pres-qc 1,2 --order-report reports/arctic ./parquet

# Mark the upcasts into a copy, with both reports
ctddump markpres --order-report report/convert/checkpres/nrt_mo_gl \
  --upcast-report report/convert/upcast/nrt_mo_gl ./parquet ./marked

# The upcast reports at 3 levels per pass instead of 5
ctddump upcast-recount --min-upcast-levels 3 \
  report/convert/upcast/nrt_mo_gl.measures.tsv report/convert/upcast/sweep/L3/nrt_mo_gl
```

The order check reads files one at a time, in fixed row windows
(`CTDDUMP_CHUNK_ROWS`). The marking reads the few columns it needs of one file
whole, then copies the file in row windows, so memory follows the size of one
file.
