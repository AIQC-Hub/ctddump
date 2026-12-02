# Output schema

Every converter produces the **same** observation-level flat table, so files
from different sources can be merged directly.

| Column | Type | Notes |
|--------|------|-------|
| `platform_code` | `String` | |
| `profile_no` | `u32` | see [Row order and numbering](#row-order-and-numbering) |
| `profile_time` | `f64` | days since 1950-01-01 |
| `profile_timestamp` | `Datetime(ms)` | Unix milliseconds |
| `observation_no` | `u32` | see [Row order and numbering](#row-order-and-numbering) |
| `longitude` / `latitude` | `f32` (NRT) / `f64` (CORA) | `generic`: as NRT for `time-depth`, as CORA for `profile-level` |
| `profile_longitude` / `profile_latitude` | `f32` (NRT) / `f64` (CORA) | from `PRECISE_*` or expanded `DEPLOY_*`; NaN when unavailable (always for `generic`) |
| `time_qc` / `position_qc` | `String` | `""` if absent |
| `direction` | `String` | the profile's direction mark: `A`, `D` or `U`; `""` for a fill cell; null when the file has no direction variable (see [Direction](#direction)) |
| `filename` | `String` | source file stem |
| `temp`, `psal`, `pres`, `deph` | `f32` | NaN where missing |
| `temp_qc`, `psal_qc`, `pres_qc`, `deph_qc` | `String` | single-char flag; `""` if missing |
| `temp_dm`, `psal_dm`, `pres_dm` | `String` | data mode: `R`, `A`, or `D`; `""` when unknown (see below) |
| `pres_conv`, `deph_conv` | `i8` | `1` = value derived by conversion |

From [`markpass`](./commands/markpass.md) on (the cleaned and de-duplicated
files), four more columns follow `direction`, and the two source columns of
`markpres` stay (from 0.42; see [The upcast mark columns](#the-upcast-mark-columns)):

| Column | Type | Notes |
|--------|------|-------|
| `cast_pass` | `String` | the profile's pass: `down`, `up`, or `mixed` (two or more passes of a cast in one profile); the same on every row of a profile (see [Passes](#passes)) |
| `mixed_by` | `String` | for `mixed`, the tests that found it: `stored`, `repeat`, `zigzag`, `branches`, `dense`, joined by `+`; `""` otherwise |
| `pass_severity` | `String` | whether a user can tell the profile's passes apart from the file: `error` (every `mixed` profile), `warning`, or `""` (from 0.42; see [Passes the marks do not describe](#passes-the-marks-do-not-describe)) |
| `pass_reason` | `String` | why: the reason codes joined by `+`; `""` with no severity |
| `src_profile_no` | `u32` | the record's `profile_no` in the per-file Parquet, before the merge renumbered it |
| `src_observation_no` | `u32` | the level's position in that record as the source file stores it |

Pressure and depth are converted to each other with the TEOS-10 (`gsw`)
routines when only one is present, and the `*_conv` columns flag which values
were derived rather than measured.

## Row order and numbering

**`concat convert` sorts each profile's observations by increasing pressure.**
A single `convert` (or `batch convert`) does not: it keeps the order of the
source file. Which order a Parquet file has depends on which step wrote it.

| Step | Observation order | `profile_no` | `observation_no` |
|------|-------------------|--------------|------------------|
| `convert`, `batch convert` | as in the source file (its level dimension) | the profile's index in the file, from 1 | the level's index in the file, from 1; levels with no valid measurement are dropped, leaving gaps |
| `concat convert` *(default)* | **increasing `pres`** within each profile | renumbered from 1 within each platform | renumbered `1..N` within each profile, following increasing `pres` |
| `concat convert --no-pres-sort` | as in the source files | renumbered | renumbered `1..N`, following the source order |
| `concat convert --no-renumber` | as read, unsorted | kept from the input | kept from the input |

Details of the default `concat convert`:

- Rows are sorted by `platform_code, profile_timestamp, longitude, latitude,
  pres`. Profiles are therefore in time order within each platform, and the
  observations of a profile run from the surface down.
- Rows whose `pres` is missing are dropped first, so a profile with no
  pressure at all disappears here. With `--keep-na-pres` they are kept and
  sorted to the end of their profile, after the valid pressures.
- Observations with the same pressure keep their source order (by file path,
  then by position in the file).
- `profile_no` is assigned per distinct `(platform_code, profile_timestamp,
  longitude, latitude)`. Two profiles from different files that share all four
  become one profile, and the pressure sort interleaves their observations.
  `filename` still tells them apart. On files marked by `markpres`, whether a
  row belongs to an upcast `markpres` separated is part of the key too: the
  upcast is a profile of its own, numbered right after its downcast.
- All other columns move with their row; nothing is interpolated or averaged.

The pipeline scripts and the regional workflows merge with the default, so
their merged Parquet files, and everything cleaned, de-duplicated, or
summarised from them, are sorted by pressure. A full down-and-up cast becomes
two profiles: [`markpres`](./commands/markpres.md) marks the upcast before the
merge, the merge keeps it apart, and [`markpass`](./commands/markpass.md) marks
it `up` (or drops it, with `--upcast drop`). Pass
`--no-pres-sort` to keep the acquisition order instead (see
[`concat`](./commands/concat.md)). To find the profiles whose source order is
not increasing in pressure, run [`markpres`](./commands/markpres.md) with
`--order-report` on the per-file Parquet before the merge.

### The upcast mark columns

Between `markpres` and `markpass`, every row carries six more columns.
`markpass` removes four of them and keeps `src_profile_no` and
`src_observation_no` (from 0.42), so the cleaned and de-duplicated files have
the schema above, with `cast_pass`, `mixed_by` and the two source columns. With
them, the stored order of any record can be rebuilt (sort by `filename`,
`src_profile_no`, `src_observation_no`); a record `markpres` split into a
downcast and an upcast keeps its own numbers in both profiles.

| Column | Type | Meaning |
|--------|------|---------|
| `src_profile_no` | `u32` | the record's `profile_no` in the source file |
| `src_observation_no` | `u32` | the level's `observation_no` in the source file: its stored order, which survives the merge's sort |
| `src_direction` | `String` | the record's direction mark, as in `direction` |
| `src_pass` | `String` | the pass the row belongs to, from the stored order: `down`, `up` (an upcast `markpres` separated: the merge keeps these rows apart), `mixed` (the record holds two or more passes) or `whole` (a full cast kept whole) |
| `upcast_outcome` | `String` | the record's outcome: `trimmed`, `dropped`, `kept_down`, `kept_up_only`, `kept_whole`, `mark_up`, `mark_down` or `sorted` |
| `is_upcast` | `bool` | `true` for a level of a separated upcast, which `markpass --upcast drop` drops |

## Direction

The Copernicus in situ files have a per-record variable that says which way
the record was taken: `DIRECTION(TIME)` in the NRT files and `DIRECTION(N_PROF)`
in some CORA files. `direction` copies it to every observation of the profile:

| Code | Meaning |
|------|---------|
| `A` | ascending profile (an upcast) |
| `D` | descending profile (a downcast) |
| `U` | unknown |

A fill cell (`" "`) and any other character give `""`. A file without the
variable, or with one that cannot be read as a per-record mark, gives null
(from 0.42; before, `""` too, so the two could not be told apart). The reports
write a fill cell as `fill` and no variable as `none`. Of the products the pipeline reads, the Mediterranean global and regional
NRT files and the Arctic global NRT files carry it; the Baltic and Arctic
regional NRT files and the CORA files do not. The `generic` format reads a
variable named `DIRECTION` too, or the one `[variables] direction` names.

The stored pressures decide which records form a full cast's upcast (see
[`markpres`](./commands/markpres.md)); the mark, which does not always agree
with them, decides only where they cannot: a group of `D` and `A` records of
one time and position that the pressures do not tell apart (an upcast already
sorted by depth at the source) is split, its `A` records forming the upcast
(`markpres --no-direction-split` turns this off). Treat it as the producer's claim: in the Copernicus products, `D` is
almost always right, but some platforms mark plain downcasts `A`. `markpres`
counts how often each mark agrees with the pressures, and the summary pages
show it (see
[Reading the direction report](./commands/markpres.md#reading-the-direction-report)). The merge joins records of one time and position into one profile, and
`direction` stays with each row, so a joined profile can hold rows of different
marks.

### Passes the marks do not describe

One mark per record cannot describe a record that holds two passes, and a user
of the data has nothing else to tell the passes apart by. `markpass` therefore
gives each profile a `pass_severity` and a `pass_reason` (from 0.42), from its
`cast_pass` and the set of marks on its rows (`A`, `D`, `U`, fill, no
variable):

| Severity | Reason | When |
|----------|--------|------|
| `error` | `no_variable` | a `mixed` profile with a row from a file with no direction variable |
| `error` | `fill` | a `mixed` profile with a fill cell |
| `error` | `unknown` | a `mixed` profile with a `U` row |
| `error` | `one_mark` | a `mixed` profile whose rows all carry the same `A` or the same `D`: one mark for several passes |
| `error` | `several_marks` | a `mixed` profile whose rows carry two or more different marks (fill and no variable count) |
| `warning` | `several_marks` | a `down` or `up` profile whose rows carry two or more different marks, such as one cast stored as a `D` and a `U` record whose levels interleave |
| `warning` | `against_order` | a `down` profile with an `A` row, or an `up` profile with a `D` row |
| `warning` | `up_unmarked` | an `up` profile with no `A` or `D` row: no variable, fill or `U`; its pressures still show the direction |

Every `mixed` profile is an error, with at least one reason; a `down` profile
with no mark or `U` gets nothing, since its pressures show the direction.
Several reasons are joined by `+` in the order of the table (`unknown+several_marks`).
Data converted before 0.42 has `""` for both a fill cell and no variable, so
its profiles read as `fill`.

## Passes

[`markpass`](./commands/markpass.md) gives every profile a `cast_pass`:

| Value | Meaning |
|-------|---------|
| `down` | a downcast, or a profile with no sign of a second pass |
| `up` | an upcast: the upcast of a full cast that `markpres` separated, or records stored bottom up with no downcast |
| `mixed` | two or more passes of a cast in one profile, which sorting by pressure cannot make right; kept whole and only marked |

`mixed_by` says which tests found a mixed profile: `stored` (the stored order
of a source record goes down and up more than once), `repeat` (many levels
repeat a pressure with a different temperature), `zigzag` (the sorted levels
alternate between two smooth passes), `branches` (the sorted levels lie on an
upper and a lower smooth branch, in any interleave) and `dense` (far more
levels than the platform's casts, on irregular pressure steps: several passes
binned together). A downcast and its upcast share platform,
time and position, so identify a profile by `(platform_code, profile_no)`.

## Data mode

The `*_dm` columns record how each value was processed:

| Code | Meaning |
|------|---------|
| `R` | real-time |
| `A` | adjusted in real time |
| `D` | delayed mode |

The code is copied from the source file; ctddump never infers it. Where it
comes from depends on the source:

- **NRT, with a `<PARAM>_DM` variable** (`TEMP_DM`, `PSAL_DM`, `PRES_DM`; found
  in some Arctic files, whose parameters then carry `data_mode = "M"` for
  "mixed"): the per-observation code is copied through. A fill cell becomes `""`.
- **NRT, without one**: every observation gets the parameter's `data_mode`
  attribute when it is `R`, `A`, or `D`. Any other attribute, notably `"M"`,
  says the mode varies per observation without saying how, so the column is
  `""`; a missing attribute gives `""` too.
- **NRT pressure derived from depth** (`pres_conv = 1`): `pres_dm` is taken from
  `DEPH_DM` (or DEPH's `data_mode` attribute), the same way `pres_qc` takes
  `deph_qc`.
- **CORA**: there are no per-parameter data-mode variables, so all three columns
  hold the profile's `DATA_MODE`, repeated on each of its observations (`""` if
  the file has no `DATA_MODE`, or for a profile whose cell is a fill value).
- **`generic`**: as NRT for the `time-depth` layout and as CORA for
  `profile-level`, except that `[defaults] data_mode` replaces `""` when the
  file has no data mode at all (see
  [Your own NetCDF files](./your-own-netcdf.md#how-values-are-read)). A `"M"`
  attribute stays `""` even with a default.

A parameter the file does not have at all (all NaN) has `""` as well.

`convert` and `batch convert` print one warning per file whose data mode is
left empty for a whole variable (a `"M"` attribute without `<PARAM>_DM`, no
data-mode information at all, or a CORA file without `DATA_MODE`), naming the
variables. Fill cells inside a data-mode variable are not reported.

Keep in mind when using these columns:

- `""` means "no code in the file", not "no measurement": a valid value can
  have an empty data mode, and a missing value can have a code.
- The values and flags are always the ones in `TEMP` / `TEMP_QC` (and so on);
  `*_ADJUSTED` variables are never read. In Copernicus NRT files the
  delayed-mode values and flags are in those variables, with `<PARAM>_DM`
  saying which observations they are.
- CORA's `DATA_MODE` comes from the original observation. CORA re-processes
  the QC of every profile, so `R` there does not mean the flags are real-time
  ones.
