# Changelog

## [Unreleased]

## [0.43.1] - 2026-12-03

Needs a rerun from the NetCDF (`convert_data.sh all`, then clean, dedup, compare and summary): `convert` changed.

### Added
- `convert` treats Sea-Bird's bad value, exactly -9.99e-29 (as float32 or float64), in temperature and salinity as missing: the levels stay with those values missing, and `dropna` drops a profile left with no temperature or no salinity (asked for by nrtqc-diff: about 46,000 levels in 0.42, some flagged good). A new level column `bad_value` names the variables that held it (`temp`, `psal`, `pres`, `deph`, joined by `+`); pressure and depth keep the value and are only named. A level that held it is kept by `convert` even when nothing else is left, so it is counted
- `report bad-values SRC [DEST]`: per platform, variable and input flag, the levels and profiles that held the value. `convert_data.sh` writes it as `report/convert/<stem>.bad_values.tsv`

### Changed
- `dedup` drops only the obvious duplicates (asked for by nrtqc-diff: removing data is the one step nobody downstream can undo). It drops the duplicates by date and position as 0.42 did: the records of one file linked as copies count as one profile (0.42 joined them), and of the profiles with one key the one with the most levels is kept, then the first in the file. It drops copies too, keeping the first in the file. Profiles linked as the same record stored again (another binning, shifted or stretched pressures, or different data) or as the same values under another key are all kept, linked by `dup_group` and `dup_reason`
- A new reason `copy`: two records of one file with the same platform, time and position, the same pressures, and temperature and salinity within 0.01 at every level (identical, or one stored at lower precision, as DESI:2744; their QC flags may differ). `record` now means the other such records. Option `--copy-tolerance` (on `dedup` too; `0` for identical values only)
- `markdup` adds `dup_drop` (`dedup` drops the profile). `dup_keep` marks the one profile that stands for its group: of those not dropped, the most levels, then the first in the file. QC flags no longer take part (0.43.0 preferred the copy with fewer bad flags, which let producer flags decide which data stay). `dedup` follows `dup_drop`, and on a file marked by 0.43.0 still follows `dup_keep`. After `dedup`, `is_dup` is true where the profile is still linked to another kept profile
- `markdup` marks repeated levels inside a profile, and drops none: `obs_dup` is `copy` where a level repeats the pressure, temperature and salinity of an earlier level of its profile, `pres` where it repeats only the pressure, and `obs_dup_of` gives that level's `observation_no`. Users decide what to do with them. Its log line counts them
- The duplicates TSV gains `dup_drop`; the pairs TSV gains `dt_seconds` (the time apart) and `dropped` (`a`, `b`, `both` or empty), and lists `copy` pairs under their own reason
- `compare` leaves out the profiles linked to another that stands for their group (`dup_keep` false), so a group counts once, as in 0.43.0; `--all-linked` counts them all
- The summary page's Duplicates by reason table gains a Removed column, and the duplicate stages say what is removed

## [0.43.0] - 2026-12-03

Needs a rerun from the merge (`convert_data.sh merge`, then clean, dedup, compare and summary); the per-file Parquet of 0.42 can be reused.

### Added
- The same cast stored again in one file is no longer joined into one profile (asked for by nrtqc-diff). Records of one file with the same platform, time and position whose pressure ranges overlap (touching at one level is allowed) are kept apart by `markpres`, in a new column `src_part` (`0`, then `1`, `2`, ... for the copies). `concat convert` makes each copy a profile of its own, numbered after all of its platform's other profiles, so the numbers of every other profile stay those of 0.42. Records with both temperature and salinity take the parts first, so the profile's number stays with a complete record. A group stays joined when no part would hold every variable the group has (a temperature record and a salinity record of one cast); a copy with less (only the pressures, or only the temperature) is split off, and `dropna` may drop it. `markpres --upcast-report` writes `<prefix>.records.tsv`, one row per record of such a group with its part and pressure range, and `--no-split-records` restores the 0.42 join. `markpass` removes `src_part`
- `markdup` finds duplicates in three ways, given in a new column `dup_reason`: `record` (the copies above), `key` (the same date and rounded position, as before) and `values` (the same data under a key of its own, often under another platform code: the same number of levels, at least 5, at most 24 h and 0.1° apart, and level by level in pressure order temperature and salinity within 0.005 and pressure within 0.1 dbar plus 1%). Linked profiles form one group. Options `--no-values`, `--values-max-hours`, `--values-max-deg`, `--values-min-levels`, `--values-tolerance`, `--values-pres-tolerance`, `--values-pres-share` (on `dedup` too)
- `markdup` adds `dup_group` and `dup_keep` beside `is_dup`, and the duplicates TSV gains `filename`, `n_bad`, `dup_reason` and `dup_keep`. `--pairs TSV` writes every pair linked by `record` or `values`, with the levels matched and how many have different `temp_qc`, `psal_qc` or `pres_qc` flags, so copies whose QC disagrees can be found. `dedup_data.sh` writes it as `<stem>.pairs.tsv`
- `markpass` writes per-profile facts after `pass_reason`, the same on every row of a profile: `temp_resolution`, `psal_resolution`, `n_pres`, `pres_density`, `pres_density_ratio`, `pres_irregularity`, `pres_source` (`PRES`, `DEPH` or `PRES+DEPH`) and the `branches` measures `branches_temp_sep`, `branches_temp_ratio`, `branches_temp_switch` and the same for `psal`. A fact that cannot be measured is null
- Every Parquet file a step writes carries `ctddump_version`, `ctddump_step`, `ctddump_settings` (JSON) and `ctddump_history` (the earlier steps, oldest first) in its key-value metadata. Keys of other tools are kept when all inputs agree on them. Before 0.43 no step wrote any key-value metadata, so none was dropped
- The summary page's Mark duplicates section gains a Duplicates by reason table

### Changed
- In each duplicate group the profile kept is the one with the most levels, then the fewest levels with a bad flag (`3` or `4` in `temp_qc`, `psal_qc` or `pres_qc`), then the first in the file; before, the first on a tie. `dedup` follows `markdup`'s `dup_keep` when the file has it, and keeps `dup_group`, `dup_reason` and `dup_keep`
- `branches` (test 4) marks branches closer than 4 steps of the data's resolution only when the pressure steps are irregular too (at least 0.4, as `dense` measures it). In flat Baltic casts stored at 0.01, a salinity flipping by one or two counts on a regular grid looked like two passes (FYN6100014:490, FYN6100052:196). Merged passes step irregularly, so the close merges in the Arctic stay marked. Options `--branches-close-steps`, `--branches-close-irregularity`
- `markpass --dense-skip CODES` (default `SHIP`): test 5 does not run on these platform codes. `SHIP` is a catch-all code, so its median density means little; it marked about 170 profiles each in Arctic NRT GL and Arctic CORA

## [0.42.1] - 2026-12-03

### Changed
- The summary pages explain each section in a few short, plain sentences instead of long paragraphs. The Mark passes section names all five tests in one line each. The Direction marks section now says that `markpres` uses the marks to split a full cast whose pressures cannot tell the passes apart (it said they were never used). The site's front page, its README and the per-product notes from `summary_data.sh` are shorter too
- The summary pages list each section's report files on one line, relative to `--report-dir` (or `--out-dir`), instead of one absolute path per line. The Mark passes section is cut further: three sentences for the section and one short line for each table

## [0.42.0] - 2026-12-02

### Added
- Two more tests for `mixed`, for the merged passes 0.41 marked `down` (found and labelled by nrtqc-diff). Both use only the values and pressures in the file, and neither runs on `up` profiles:
  - `branches` (test 4): two passes in any interleave, even (one level of each by turns) or uneven (one level of one pass for two or three of the other), lie on an upper and a lower smooth branch. Each level goes to a branch by its side of the midpoint of the offsets from a line fitted in pressure over the 7 levels around it; in a window of 40 levels (every 10; the whole profile when shorter, from 15 levels) the branches must be at least 0.02 apart (and twice the data's resolution), smooth on their own (roughness at most 0.1 of the separation) and change at 45% or more of the steps. On temperature and salinity apart. Options `--branches-trend-levels`, `--branches-window`, `--branches-step`, `--branches-min-levels`, `--branches-min-sep`, `--branches-max-ratio`, `--branches-min-switch`
  - `dense` (test 5): three or more passes binned together on nearby pressures: at least 40 distinct pressures, at least 1.5 times the platform's median density (distinct pressures per dbar, over its `down` profiles in the file with at least 20 distinct pressures over 5 dbar, at least 20 of them), and irregular pressure steps (median coefficient of variation over windows of 20 steps at least 0.5). Decided once the whole file is read. Options `--dense-min-ratio`, `--dense-min-irregularity`, `--dense-min-levels`, `--dense-min-profiles`
  - `mixed_by` can name `branches` and `dense` (after `stored`, `repeat`, `zigzag`). The `--pass-report` TSVs gain the settings and `n_branches`, `n_dense` (summary), `n_branches`, `n_dense`, `n_density_base`, `density_median` (platforms), and each test's measures (profiles: `branches_temp_sep`, `branches_temp_ratio`, `branches_temp_switch`, the same for `psal`, `n_pres`, `density`, `density_ratio`, `gap_irregularity`). The summary page's Mark passes tables gain the two tests
- Each profile whose passes a user cannot tell apart from the file is flagged, with a severity and a reason (asked for by nrtqc-diff). `markpass` adds two columns after `mixed_by`, the same on every row of a profile:
  - `pass_severity`: `error` for every `mixed` profile (one direction mark per record cannot describe two passes), `warning`, or `""`
  - `pass_reason`: codes joined by `+`. Errors: `no_variable` (a row from a file with no direction variable), `fill` (a fill cell), `unknown` (`U`), `one_mark` (one `A` or `D` on all rows), `several_marks` (two or more different marks). Warnings, on `down` and `up` profiles: `several_marks` (such as one cast stored as a `D` and a `U` record whose levels interleave), `against_order` (a `down` profile with an `A` row, an `up` profile with a `D` row), `up_unmarked` (an `up` profile with no `A` or `D`)
  - The `--pass-report` TSVs count the profiles by severity and reason (`n_error`, `n_warning`, `n_error_<reason>`, `n_warning_<reason>`; summary and platforms) and the platforms with any (`platforms_*`, summary); the profiles TSV lists the warned `down` profiles too, with both columns. `report parquet` counts `error_profiles` and `warning_profiles` and lists both columns at the profile level. The summary page gains a table of the profiles and platforms by severity and reason, and a Warnings column in the platforms with mixed profiles
- `markpres --upcast-report` writes `<prefix>.direction_files.tsv`: each source file and platform, whether the file has a direction variable (`direction_variable`), and its records by mark (`n_a`, `n_d`, `n_u`, `n_fill`, `n_none`). The summary page's Direction marks section gains a Files table: files with and without the variable, and the records holding a fill value

### Changed
- `markpass` (and `droppres`) keep `src_profile_no` and `src_observation_no` in their output, so the cleaned and de-duplicated files carry each level's source record and stored position, and the stored order of any record can be rebuilt (sort by `filename`, `src_profile_no`, `src_observation_no`). A record split into a downcast and an upcast keeps its own numbering in both profiles. `upcast_outcome`, `is_upcast`, `src_direction` and `src_pass` are still removed
- `direction` is null when the source file has no direction variable (or one that cannot be read as a per-record mark), and stays `""` for a fill cell; before, both were `""`. `src_direction` follows it. The reports write the two as `none` and `fill` (`direction.tsv`, the measures and order reports, the markpass profiles TSV), and the summary pages show them as two rows. Data converted before 0.42 reads as `fill`; a `direction.tsv` from before 0.42 is shown as no variable. Needs a rerun from `convert`

## [0.41.0] - 2026-12-02

### Added
- Every profile is marked as a downcast, an upcast, or mixed (two or more passes of a cast in one profile), and nothing beyond the 0.37 filters is dropped by default. The cleaned and de-duplicated files gain two columns after `direction`: `cast_pass` (`down`, `up` or `mixed`, the same on every row of a profile) and `mixed_by` (for `mixed`, the tests that found it: `stored`, `repeat`, `zigzag`, joined by `+`). Mixed profiles are kept whole and only marked: sorting them by pressure does not make a valid profile
  - `markpass` command (in `droppres`'s place in the pipeline, after `dropqc` and `filter`, before `dropna`): marks the profiles and removes `markpres`'s columns. `--upcast keep` (default) keeps the upcasts `markpres` separated as `up` profiles; `--upcast drop` drops them as 0.38 to 0.40 did. `--pass-report PREFIX` writes the marks (`.summary.tsv`, `.platforms.tsv`, and `.profiles.tsv` for every up and mixed profile with the tests' measures); `--report PREFIX` writes the cast counts `droppres --report` wrote
  - Three tests for `mixed`: `stored` (`markpres`, on each record's stored order: two or more passes, cut at every turn of at least `max(0.5 × range, 5 dbar)` and of at least 5 levels each, other than a downcast followed by an upcast); `repeat` (after the sort: levels repeating a pressure with a temperature 0.01 °C or more apart, at least 10% of the levels and at least 5); `zigzag` (after the sort: two passes on different levels alternating, a = 0.02, m = 10, c = 0.5, on temperature and salinity apart). The settings of the last two are options (`--repeat-min-share`, `--repeat-min-levels`, `--repeat-min-diff`, `--zigzag-min-offset`, `--zigzag-min-run`, `--zigzag-max-smoothness`); tests 2 and 3 are ports of nrtqc-diff's reference (A20) and mark exactly its profiles on the 0.40 data. `repeat` is not run on `up` profiles, whose densely sampled glider climbs share pressures within one pass; `--repeat-up` runs it on them too
  - `markpres` adds a sixth column, `src_pass` (`down`, `up`, `mixed` or `whole`), and `--upcast-report` writes `<prefix>.passes.tsv`, the records whose stored order holds two or more passes
  - A group of a `D` record and an `A` record of one time and position that the pressures cannot tell apart (an upcast already sorted by depth at the source) is split by the marks, the `A` records forming the upcast (case `split_by_mark`, outcomes `mark_up`/`mark_down`; the cast summaries gain `n_split_by_mark`). `markpres --no-direction-split` turns this off
  - `clean_data.sh --upcast keep|drop` (default `keep`); the stage is `clean/markpass` (`droppres` is accepted as the command name)
  - `report parquet` counts `up_profiles` and `mixed_profiles` (global and platform levels) and lists `cast_pass` and `mixed_by` (profile level) when the file has them
  - `report summary`: the cleaning stage is **Mark passes**, with the profiles by mark and test and the platforms with the most mixed profiles beside the cast tables, worded for upcasts kept apart or dropped. Report trees from 0.38 to 0.40 (`clean/droppres/`) are still read

### Changed
- `concat convert` keeps the upcast `markpres` separated (rows with `src_pass = up`) as a profile of its own, with its downcast's platform, time and position and the next `profile_no`; no other profile's number moves. On unmarked files the merge is unchanged
- `markdup` and `dedup` key an `up` profile apart when the file has `cast_pass`, so a downcast and its own upcast are not duplicates of each other
- A full cast stays whole (marked `mixed` by `stored`) when keeping its upcast apart would leave it without a variable the downcast has, since `dropna` would drop that part
- `droppres` is now `markpass --upcast drop`: with `markpres --no-direction-split` its data is that of 0.40 plus the two mark columns (`profile_no` can differ where upcasts were numbered before being dropped)

## [0.40.0] - 2026-11-30

### Added
- The summary pages show the direction marks. `report summary` gains a **Direction marks** section after Pressure order, from `markpres`'s `direction.tsv`: records by mark, each mark against the stored order of its pressures with the marks that disagree (`A` records stored going down, `D` records stored going up), and the 10 platforms with the most of them. `report upcast` (the cross-product Full casts page) gains a table with one row per product. Pages built from reports without `direction.tsv` are unchanged
- Docs: a "Reading the direction report" section on the `markpres` page, and a note in the output schema that the mark is the producer's claim and can contradict the pressures

## [0.39.0] - 2026-11-30

### Added
- The direction marks of the Copernicus files are read and carried, but not used to decide. The in situ format has a per-record `DIRECTION` (`A` ascending, `D` descending, `U` unknown, `" "` fill), `DIRECTION(TIME)` in the NRT files and `DIRECTION(N_PROF)` in some CORA files. The Mediterranean global product stores each split cast as a `D` downcast record and an `A` upcast record, and also marks some single downcast records `A`, so the mark is reported beside the pressures for comparison:
  - `convert` and `batch convert` write a `direction` column (`String`, after `position_qc`): the profile's `A`, `D` or `U`, or `""` when the file has no `DIRECTION` or the cell is a fill value. The `generic` format reads `DIRECTION` too, or the variable `[variables] direction` names (`""` for none)
  - `markpres` adds a fifth column to its marked copy, `src_direction` (the source record's mark, kept per observation as `src_profile_no` is), which `concat convert` carries and `droppres` removes. `droppres` still accepts files marked by 0.38, which lack it
  - `markpres --upcast-report`: the measures TSV gains a `direction` column (after `outcome`), for the records it already lists. A new `<prefix>.direction.tsv` counts every record, listed or not, by platform, mark, stored order (first against last pressure) and class, so a plain downcast marked `A` is counted there
  - `markpres --order-report`: the profiles TSV gains a `direction` column (after `kind`)
  - `sqlite` exports `direction` with the observations, since a merged profile can join records marked differently

### Changed
- The pressures still decide which pass of a full cast is kept: the casts found, the levels marked and the profiles and observations kept are those of 0.38.0. The Parquet schema gains `direction` (every converted and merged file, and the cleaned and de-duplicated outputs) and `src_direction` (between `markpres` and `droppres`)

## [0.38.0] - 2026-11-29

### Added
- Full down-and-up CTD casts keep their downcast. `concat convert` sorts each profile by pressure, which interleaved the two passes of a cast (every pressure held one value from the way down and one from the way up), so tests that compare neighbouring levels compared the two passes. The casts can only be told from the stored order, so they are now marked before the merge and dropped during cleaning:
  - `markpres` command (replaces `checkpres`): reads the per-file Parquet in stored order. `--order-report PREFIX` writes the pressure-order report `checkpres` wrote. With `<dest>`, it writes a copy of each file with four columns: `src_profile_no` and `src_observation_no` (the source record and level order, which survive the merge's renumbering), `upcast_outcome` (`trimmed`, `dropped`, `kept_down`, `kept_up_only`, `kept_whole` or `sorted`) and `is_upcast`. A full cast in one record has the levels after its deepest marked; a cast split over records of the same file, platform, time and position has its upcast records marked whole; groups of upcast records only are kept. A cast whose upcast holds its only valid temperature or salinity is kept whole (`kept_whole`), since dropping the upcast would leave the profile without that variable and `dropna` would drop it. A pass needs at least `--min-upcast-levels` levels (default 5) and a rise (or descent) of at least `--min-upcast-rise` of the record's pressure range (default 0.5) and `--min-upcast-dbar` dbar (default 5); `--upcast keep` marks nothing. `--upcast-report PREFIX` writes the casts found and the measures of every record looked at, over whole files
  - `droppres` command: drops the marked levels from a merged file, renumbers `observation_no` in the profiles that lost rows, and removes the four columns. `--report PREFIX` counts the casts in the rows it sees. It runs after `dropqc` and `filter`, so the counts are those of the data that is kept (inside the region box, after QC), and before `dropna`, which must judge a profile without its upcast
  - `upcast-recount` command: decides the casts again at other settings from `markpres`'s measures TSV in seconds, with reports identical, byte for byte, to `markpres` at those settings
  - `convert_data.sh` runs `markpres` before each merge (marked copies in `output/convert/marked/`, reports in `report/convert/checkpres/` and `report/convert/upcast/`) and merges the marked copies; `merge` re-marks and re-merges the existing per-file Parquet; the optional `sweep` recounts at the defaults and with one setting changed at a time
  - `report summary` pages gain a **Drop upcasts** cleaning stage (counts, settings, casts by case, the largest casts, platforms); `report upcast` writes one page across products (counts in the cleaned data, the settings sweep, casts to check from `check.tsv`), and `report upcast-plots` plots the records whose outcome changes with the setting. `summary_data.sh` writes both pages and `summary_site.sh` links them
- The confirmed settings (5 levels, 0.5 of the range, 5 dbar) sit in the gaps of the measured distributions: almost every record rises either under 0.1 or over 0.9 of its range, and a rise under 5 dbar is rare, so values from 0.3 to 0.8 and the floor give the same casts

### Changed
- `clean_data.sh` runs `dropqc`, `filter`, `droppres`, `dropna` (was `dropqc`, `dropna`, `filter`). `dropqc`, `filter` and `dropna` drop whole profiles, so their order among themselves does not change the result. The final cleaned data is in `output/clean/dropna/`, which `dedup_data.sh` reads
- `concat convert` merges marked and unmarked files alike; on unmarked files its output is that of 0.37.2
- Summary reports show kept pressure ranges to 2 decimals (pressures derived from depth printed as `1.9999965 to 3522.0022` before)

### Removed
- `checkpres`: use `markpres --order-report PREFIX <src>` for the same report

## [0.37.2] - 2026-11-09

### Added
- `scripts/site-CITATION.cff`: the citation of the published example site (`ctddump-report-example`, with its Zenodo DOI), and `summary_site.sh --citation FILE` to choose it. Every build copies it into the site as `CITATION.cff` by default (`--citation ""` skips it, a path of your own replaces it), and when it has a top-level `doi:` the generated site README gets a DOI badge and a Citation section. mdBook empties the site directory on every build, so a citation file or badge added there by hand did not survive a rebuild

## [0.37.1] - 2026-11-09

### Fixed
- `checkpres` aborted with a stack overflow on directories with thousands of files, such as the CORA products. It ran each file as a rayon task, and a thread waiting inside Polars picked up other files' checks and nested them on its own stack. Files are now checked on plain worker threads that never nest, and Polars' thread pool is sized to `--threads` instead of 1, which also makes the check about 1.5 times faster at 6 threads

### Added
- A Zenodo DOI badge in the README, and the concept DOI (`10.5281/zenodo.24091418`, which always resolves to the latest release) in `CITATION.cff`

## [0.37.0] - 2026-11-09

### Added
- `checkpres` command: finds profiles whose pressure does not increase in observation order, meant for the per-file Parquet before `concat convert` sorts it by pressure. Each observation with a pressure is compared with the previous one (missing pressures are skipped; a repeated pressure is fine), and a profile with a decrease is reported as `reversed` (stored bottom-up) or `non_monotonic`. It takes a directory (with `--pattern`, as `concat convert` does) or one file, handles files holding many profiles and platforms, and writes `<prefix>.profiles.tsv` (file, platform, profile, time, position, number and size of the drops, pressure range), `<prefix>.platforms.tsv` and `<prefix>.summary.tsv`. Profiles without any pressure are not checked and are counted apart, so the totals match what `concat convert` keeps. `--min-drop` ignores small drops, `--pres-qc` uses only pressures with the given flags, and `--threads` checks files in parallel with the same result for any count. A new command page documents it, and the regional workflows run it before each merge
- `convert_data.sh report` runs `checkpres` on the per-file Parquet of each unit, writing `report/convert/checkpres/<stem>.{profiles,platforms,summary}.tsv`, and `report summary` pages gain a **Pressure order** section after Conversion: the totals (reversed and non-monotonic profiles, affected platforms and files) and the 10 platforms with the most such profiles. `summary_data.sh` counts the checkpres summary as a report, so a page is made when it is the only one
- The documentation states plainly that `concat convert` sorts each profile's observations by increasing pressure (and that `convert` does not). A new **Row order and numbering** section in the output schema gives the order and the `profile_no` / `observation_no` numbering each step produces. The section also covers where missing-pressure rows go with `--keep-na-pres`, repeated pressures, and profiles from different files that share platform, time and position, which are merged and interleaved. The `concat` page, the `convert_data.sh` section and the regional workflows point to it
- The summary site's landing page and README say that the reports describe merged data sorted by pressure, with observations without a pressure value dropped
- Tests for the `--keep-na-pres` sort order and for merging profiles that share a key
- `CITATION.cff` with the citation metadata (title, author, license, version). GitHub shows a "Cite this repository" button from it, and Zenodo uses it for the archived release and its DOI. RELEASING.md keeps its version current and describes the Zenodo archiving

### Changed
- `concat convert` sorts stably: observations with the same pressure in a profile keep their source order (by file path, then by position in the file) instead of coming out in an arbitrary order. Merged output is otherwise unchanged
- The **Conversion** section of `report summary` pages says that its counts are taken after the merge, which sorts by pressure and drops observations without one, instead of "before any profile is dropped"

## [0.36.0] - 2026-11-06

### Added
- `convert` and `batch convert` print a warning for each file whose data mode is left empty for a whole variable: a `data_mode = "M"` attribute without a `<PARAM>_DM` variable, no data-mode information at all, or a CORA file without `DATA_MODE`. The warning names the variables
- `report parquet` counts observations with no data mode as `{temp,psal,pres}_dm_unknown`, after the R/A/D counts, and the `report summary` **Data mode** table gains **Unknown** columns when the report has them
- The output schema documentation says what the `_dm` columns can and cannot tell you: values and flags are always read from `TEMP`/`TEMP_QC` (never `*_ADJUSTED`), `""` does not mean a missing measurement, and CORA's `DATA_MODE` is the original observation's mode, not that of CORA's QC

### Changed
- `temp_dm`, `psal_dm` and `pres_dm` hold `R` only when the file says so. They are now `""` (unknown) instead of `R` when a parameter's `data_mode` attribute is `"M"` (mixed) and it has no `<PARAM>_DM` variable, when a parameter has neither, when the parameter is absent from the file, and when a CORA file has no `DATA_MODE` variable. Previously these all read as real-time, which could label delayed-mode data `R`. For `generic`, `[defaults] data_mode` still applies when the file has no data mode, but no longer overrides a `"M"` attribute. Files whose data mode comes from a `<PARAM>_DM` variable, an `R`/`A`/`D` attribute or `DATA_MODE` convert as before

## [0.35.0] - 2026-11-06

### Added
- CI reports test coverage to Codecov, and fails on any `cargo clippy` warning
- CI, Codecov and CodeFactor badges in the README, placed under the title
- Tests for parts of the code that had none: platform columns in `sqlite --add-col`, `report` on `markdup` output, NRT and CORA `--config` files, empty results from `filter`, `markdup`, `dedup` and `concat`, failing files in `batch` and threaded `concat`, every `--round-mode` and `--time-format`, each region's default batch pattern, and more of the `generic` mapping (packed and filled coordinates, char time QC, platform variables and attributes, mapping errors)

### Changed
- `convert` (NRT and CORA) and `header` (`nrt`, `cora`) no longer exit the process when a file cannot be read: the error is returned to the caller, as `convert generic` already did. The command line still exits with status 1, and the message is now `Error: ...` instead of `Conversion failed: ...` or `Header extraction failed: ...`

### Removed
- The unused library functions `NrtConfig::from_file`, `CoraConfig::from_file` and `convert::common::get_char_vector3`. `--config` files are unaffected

## [0.34.1] - 2026-11-06

### Added
- Link the live example report site (<https://aiqc-hub.github.io/ctddump-report-example/>) from the Introduction page of the documentation, as the README already does

## [0.34.0] - 2026-11-05

### Added
- `generic` format for your own NetCDF files: `convert generic`, `batch convert generic`, `header generic` and `batch header generic`. A TOML mapping file (`--config`) names the file's dimensions and variables, picks the `time-depth` (NRT-like) or `profile-level` (CORA-like) layout, says where the platform code lives (global attribute or per-profile char, string or integer variable), and sets defaults for values the file lacks (platform code, longitude, latitude, data mode). Every key is optional and defaults to the Copernicus name; misspelt keys are rejected. The file is checked against the mapping before converting, so a mismatch is reported by name. Time is converted from any CF `"<unit> since <date>"` units to days since 1950; fill values (`_FillValue`, `missing_value`, or the NetCDF default) become NaN, packed values are unpacked, and QC flags may be any integer type or char. `--layout`, `--time-units`, `--platform-code` and `--pattern` override the mapping. `header generic` keeps every global attribute. Output has the usual schema, so it works with the rest of the pipeline
- "Your own NetCDF files" documentation page: requirements, worked mooring and cruise examples, the mapping-file reference, how values are decoded, limits with NCO workarounds, and a troubleshooting table

### Changed
- The NRT and CORA converters read every dimension and variable name from a shared source description instead of hardcoding it. Output is unchanged (byte-identical for every test fixture)

### Fixed
- An NRT file without a `platform_code` global attribute is now reported as an error instead of crashing (panic)
- A NetCDF `_FillValue` of a type other than `float` no longer crashes the converter (panic "Unsupported type")

## [0.33.0] - 2026-11-05

### Changed
- `scripts/convert_data.sh` now defaults to `all` (convert, then report) instead of `process`, matching `clean_data.sh` and `dedup_data.sh`. A plain run previously rebuilt the Parquet but left the reports under `report/convert/` and `report/header/` from an earlier run, so `summary_data.sh` could build pages from stale figures. `process` alone still converts without reporting

## [0.32.1] - 2026-11-04

### Fixed
- The helper scripts under `scripts/` (other than `fetch_test_data.sh`) were committed without the execute bit, so a fresh clone could not run them directly as `scripts/<name>.sh`. All of them are now executable

## [0.32.0] - 2026-11-04

### Added
- Data-mode columns `temp_dm`, `psal_dm`, and `pres_dm` in the converted Parquet, each placed after its QC column. Values are `R` (real-time), `A` (adjusted in real time), or `D` (delayed mode). NRT files that ship `TEMP_DM` / `PSAL_DM` / `PRES_DM` (some Arctic files) have the per-observation codes copied through, with a fill cell stored as `""`; files without them use the parameter's `data_mode` attribute when it is `R`, `A`, or `D`, and `R` otherwise. Pressure derived from depth takes its data mode from DEPH, as its QC flag already does. CORA files have no per-parameter data mode, so all three columns hold the profile's `DATA_MODE`. The `sqlite` export carries the new columns as `TEXT` on the `observation` table, with `""` stored as `NULL`. The Output schema page has a new Data mode section
- `report parquet` counts observations per data mode: `temp_dm_r` / `temp_dm_a` / `temp_dm_d` and the same for `psal` and `pres`, at every level, placed after each parameter's statistics. Fill cells are not counted. The counts appear only for the `<param>_dm` columns a file has, so files converted before the data-mode columns existed report as before. `report summary` adds a **Data mode** table to the Conversion section with each parameter's R/A/D observation counts and their share of all observations, omitted when the Conversion report has no data-mode counts

### Changed
- The output schema has three new columns, so Parquet files converted with an earlier version cannot be passed to `concat` together with newly converted ones. Re-convert older files before merging them

### Fixed
- The `sqlite` export declared the observation QC columns (`temp_qc`, `psal_qc`, `pres_qc`, `deph_qc`) as `REAL`, so SQLite stored a flag such as `1` as the number `1.0`. They are now `TEXT`, as the documentation already stated

## [0.31.0] - 2026-08-18

### Added
- `sqlite` subcommand: export a produced Parquet data file to a SQLite database, normalised into three related tables (`platform`, `profile`, `observation`) with foreign keys and indexes on the join and time columns. The flat observation table is split by grain, so profile-level values (time, position, QC, filename) are stored once per profile rather than repeated on every row. `NaN` floats and empty QC strings become SQL `NULL`. The output path defaults to the source with a `.sqlite` extension and is not overwritten unless `--force` is given. Two options attach extra columns to a chosen table: `--add TABLE.COLUMN=VALUE` adds a constant column (type inferred as integer, real, or text), and `--add-col TABLE.COLUMN` copies an existing Parquet column through (for a `profile`/`platform` target the value must be constant within each group, else the export stops with a naming error). Like the other commands it streams in bounded memory: a first pass builds the platform and profile rows (memory follows profile count), a second streams the observations in fixed windows. SQLite is vendored into the binary, so the prebuilt archives need no system SQLite. A new command reference page documents the schema, the NULL handling, and the added-column options

## [0.30.1] - 2026-08-17

### Fixed
- The prebuilt Linux binaries failed to start on Rocky Linux 8 and other older distributions with `version 'GLIBC_2.xx' not found`, because the release runner (`ubuntu-22.04`, glibc 2.35) set the glibc floor and a glibc-linked binary runs only on that version and newer. The Linux archives are now built with `cargo-zigbuild` targeting glibc 2.17, so they run on RHEL7/CentOS7-era systems and everything newer, Rocky Linux 8 (glibc 2.28) included. A build-time check fails the release if the binary ever needs a symbol above the 2.17 floor again. macOS builds are unchanged

## [0.30.0] - 2026-08-07

### Added
- `completions` subcommand: prints a shell completion script to stdout for `bash`, `zsh`, `fish`, `elvish`, or `powershell` (generated by `clap_complete`). Once the shell loads the script, typing `ctddump ` and pressing Tab suggests the subcommands, and Tab completes a partial subcommand, flag, or enum value when one candidate remains. A new Shell completion reference page documents the per-shell install steps, and the README shows the bash quick start

## [0.29.0] - 2026-07-21

### Added
- `report summary` now includes a **Comparison** section for a stem when `report/compare/` holds any `compare` TSV that names it as the `reference`. The section shows the product's own totals (the coverage denominators, including profiles with no matchable key) and then one row per other product: common platforms and platform coverage, matched profiles and profile coverage, and, among the matched profiles, how many carry the same versus a different observation count. Percentages are recomputed from the counts, so they are independent of the compare TSV's own formatting. Absent the directory or a matching row the section is simply omitted, so a pipeline that never ran `compare` still produces a valid page

### Changed
- `compare_data.sh` is now phase 5 of the pipeline, ahead of `summary_data.sh`, since the summary pages fold in its coverage rows. It reads the de-duplicated products under `output/dedup/dedup` and writes `report/compare/`, which `summary_data.sh` then reads for each page's Comparison section. The Helper scripts documentation moves it into the phase table and full-pipeline sequence accordingly; running it standalone still works

## [0.28.0] - 2026-07-20

### Added
- `compare_data.sh` helper script: an optional cross-product analysis that runs `ctddump compare` on the de-duplicated products of `dedup_data.sh` for the Arctic, Baltic, and Mediterranean. Three comparisons run per region (`nrt-cora`, `gl-cora`, `nrt-gl`, or `all`), reading `output/dedup/dedup` (`--src` to override) and writing a two-way coverage summary each to `report/compare/`. Profiles are matched on `compare`'s default key (platform code, date, position to 3 decimals); `--no-platform-key` ignores the platform code and `--format` selects `tsv`/`text`/`json`. Like the pipeline scripts it runs the comparisons in parallel by default (`--by-region`/`--sequential` to change), skips a comparison whose input is missing so an absent regional Global product does not fail the run, and prints a confirmation block honoring `-y`. It ships in the release archive and needs only `ctddump` on `PATH`

## [0.27.0] - 2026-07-19

### Added
- `compare` subcommand: compares two Parquet files and reports how far each covers the other's platforms and profiles. Profiles are matched on the same key as `markdup` (time reduced to a date, longitude/latitude rounded to 3 decimals) except that `platform_code` is part of the key by default, since two compared files are usually extracts of the same platforms; `--no-platform-key` matches on time and position alone. Coverage is reported in both directions, because it is not symmetric: a file contained in a larger one is fully covered while covering only part of it. The second file is the reference in the first output row. For the profiles found in both files the report also says whether they carry the same number of observations, which separates "the same profiles with different cleaning applied" from "different profiles". The key column names, the time format, the rounding decimals, and the rounding mode are all configurable, and the time column may be either a datetime (`profile_timestamp`) or a float of days since 1950 (`profile_time`). Output is TSV (default), aligned text, or JSON. Each file is streamed and reduced to one record per profile, so memory follows the profile count rather than the file size

## [0.26.1] - 2026-07-19

### Changed
- The installation guide leads with the prebuilt binaries instead of `cargo install`, since they are the right route for most users and need neither a Rust toolchain nor HDF5 headers. It opens with a table of the three routes, then covers downloading and verifying an archive against `SHA256SUMS`, putting the binary on `PATH`, and what else the archive contains (the helper scripts and which external tools they still need). The system dependencies are now scoped to the two routes that compile ctddump

### Fixed
- The prebuilt-binary runner table in `RELEASING.md` still named `macos-13` and `macos-14`, which the workflow stopped using in 0.26.0. It now matches `publish.yml` (`macos-15-intel` and `macos-15`)

## [0.26.0] - 2026-07-18

### Added
- Prebuilt binaries attached to each GitHub Release, so ctddump can be used without a Rust toolchain. A `vX.Y.Z` tag now builds an archive for `x86_64`/`aarch64` Linux and `x86_64`/`aarch64` macOS and attaches them with `SHA256SUMS`. Each archive holds the stripped binary, the helper scripts, `README.md`, `LICENSE`, and `CHANGELOG.md` (about 13 MB compressed). The build enables `static-netcdf`, so the binary needs no system libraries: on Linux it links only glibc and the loader. Note the bundled scripts are not self-contained: the four pipeline scripts need only `ctddump` on `PATH`, but `download_data.sh` needs `copernicusmarine`, `summary_site.sh` needs `mdbook`, and `fetch_test_data.sh` needs `gh` and `unzip`
- `static-netcdf` feature, which builds HDF5 and netCDF from source instead of linking the system libraries, and `[package.metadata.docs.rs]` telling docs.rs to use it. docs.rs has no libnetcdf and cannot install one, so builds there failed in the `netcdf-sys` build script and the crate had no rendered API docs. The feature is off by default: ordinary builds and `cargo install ctddump` should keep installing `libhdf5-dev` / `libnetcdf-dev`, which is far quicker. Since docs.rs metadata is baked into each published version, this takes effect from this release onwards and cannot fix 0.24.2 or 0.25.0

## [0.25.0] - 2026-07-18

### Added
- Automated publishing to crates.io. Pushing a `vX.Y.Z` tag, already the last step of the release procedure, runs the test suite and uploads the crate. Authentication uses crates.io Trusted Publishing (OIDC), so no long-lived API token is stored in the repository. Because publishing cannot be undone, the job is gated: the tests run first rather than assuming CI covered the tagged commit, the job fails if the tag disagrees with the `Cargo.toml` version, and `cargo publish --dry-run --locked` builds the real tarball before the upload. Manual runs from the Actions tab default to a dry run
- Installation from crates.io is now documented: `cargo install ctddump` leads both the README and the installation guide, with the system dependencies still called out first and an escape hatch (`NETCDF_DIR` / `HDF5_DIR`) for the "A system version of libnetcdf could not be found" failure. The README also gains a crates.io version badge and link

### Changed
- `RELEASING.md` documents what a tag push now triggers, the one-time Trusted Publishing setup that must stay in sync between crates.io and the GitHub environment, and the window between pushing `main` and pushing the tag where the publish workflow can be rehearsed as a dry run

## [0.24.2] - 2026-07-18

### Fixed
- CI no longer runs the runner out of disk while saving its cache. The cache step tarred all of `target/`, which holds 20 integration-test binaries that each statically link their own copy of Polars, and zstd failed writing the tarball. The job now uses `Swatinem/rust-cache`, which caches only dependency artifacts (dropping `incremental/` and this workspace's own crates before saving), reclaims more runner disk up front, and deletes the test fixtures and `incremental/` after the tests so the cache save has room. `actions/checkout` moves to v7, so every pinned action runs on Node 24

## [0.24.1] - 2026-07-18

### Added
- Package metadata for publication to crates.io: `description` (required by the registry), plus `repository`, `homepage`, `documentation`, `readme`, `keywords`, and `categories` for the crate page. An `exclude` list keeps development-only material (`CLAUDE.md`, `.claudeignore`, `.github/`, `docs/`, `scripts/`, `RELEASING.md`) out of the published tarball, taking it from 84 files to 51. The docs and helper scripts remain in the repository, and the hosted documentation is unaffected

## [0.24.0] - 2026-07-18

### Added
- The "Filter by region" section of `report summary` gains a **Bounding box** table: the minimum and maximum longitude and latitude of the profiles that survived the filter, in decimal degrees. The extremes are aggregated from the per-platform extent columns of the stage TSV, so they span every platform in the file. When the Conversion report is present a second `Original` column gives the same extremes before any cleaning ran, showing how far the filter tightened the box. Profiles with a missing position are ignored, and the table is omitted when no profile has a valid position (so stage TSVs without the extent columns are unaffected)

## [0.23.0] - 2026-07-18

### Added
- `convert_data.sh`, `clean_data.sh`, and `dedup_data.sh` gain `--time-log FILE`: the `--time` measurements are written to FILE (the option implies `--time`) instead of the screen, so normal progress stays visible. The file is created fresh each run, and in parallel mode each worker appends its own `timed …` lines. A bad path fails fast up front

## [0.22.1] - 2026-07-17

### Changed
- Removed em dashes from all human-facing documentation for a consistent house style: `README.md` (whose documentation links are now a bulleted list) and every page under `docs/src/`. The no-em-dash convention is recorded in `CLAUDE.md`

## [0.22.0] - 2026-07-17

### Added
- `convert_data.sh`, `clean_data.sh`, and `dedup_data.sh` gain a `--time` option (off by default): each `ctddump` step is wrapped in GNU time and its wall-clock seconds and peak resident memory are logged as a `timed <step>: …` line. Requires GNU time (the `time` package, not the shell builtin); the scripts resolve `/usr/bin/time` or `gtime` and verify it up front, and honour `CTDDUMP_TIME_BIN`. Peak RSS is per `ctddump` process; for comparable per-step wall times pair it with `--sequential`

## [0.21.1] - 2026-07-17

### Added
- Link the published live example report site (<https://aiqc-hub.github.io/ctddump-report-example/>) from the README and the `summary_site.sh` section of the docs, as a static, point-in-time sample of that pipeline phase's output

## [0.21.0] - 2026-07-17

### Added
- `summary_site.sh` now makes the built site directory a self-contained, publishable repository: alongside the `.nojekyll` that mdBook already writes, it copies in a `LICENSE` (the project's own by default; `-l/--license FILE` to override, `--license ""` to skip) and writes a short `README.md` describing the site. This lets the output directory be pushed straight to a publishing repository (e.g. `ctddump-report-example`)

## [0.20.0] - 2026-07-17

### Changed
- `summary_site.sh`'s built-in book title default is now `ctddump: CTD data summary reports` (was `CTD data summary reports`), so the generated site identifies itself as ctddump output. Still overridable with `-t/--title` and ignored when a custom `--config` is supplied

## [0.19.0] - 2026-07-17

### Added
- The three labelled Mark-duplicates tables in `report summary` (Duplicates within a platform, Duplicates across platforms, Duplicate group sizes) each carry a short explanation of what they show, alongside the existing per-section prose
- `summary_site.sh` helper script: renders the Markdown summary pages from `summary_data.sh` into a static local web site with [mdBook](https://rust-lang.github.io/mdBook/). Reads pages from `-s/--src` (default `summary`) and writes the built site to `-d/--dest` (default `site`), grouping chapters into one part per region. Each chapter's name is taken from the page's own top-level heading, so titles stay defined in one place. A `book.toml` is written for you, or pass `-c/--config FILE` to use your own (`-t/--title` sets the title of the built-in template). A region with no pages is skipped; no pages at all is an error rather than an empty site. Requires mdbook on PATH

### Fixed
- `report yaml` reported an inconsistent pair: `has_time` tested for the `TIME` data variable while `has_position` tested for the `POSITION_QC` flag, so the `report summary` File summary listed "with TIME" beside "with POSITION_QC". The two columns are now the profile-level QC pair they were meant to be, renamed `has_time_qc` / `has_position_qc` (testing `TIME_QC` / `POSITION_QC`), matching the `time_qc` / `position_qc` output columns and what `dropqc` filters on. **Breaking** for anything consuming the `report yaml` TSV by column name

### Changed
- Every helper script's configuration block now ends with `Run with -h/--help to see all options.`, so the full option list is discoverable from the confirmation prompt that each script prints by default
- Generated summary pages no longer use em dashes. The section prose is reworded, the pipeline page titles now separate region and product with a colon (`Arctic Ocean: CORA reanalysis`), and an empty "Extra parameters" cell reads `none` instead of a dash. Guarded by a test over both the Markdown and HTML renderers

## [0.18.0] - 2026-07-16

### Added
- `report summary` gains `--title TEXT`, replacing the default `Summary: <stem>` page heading with a human-readable one, and `--note TEXT` (repeatable), rendering caller-supplied notes under the title. Both are plain text and escaped in HTML output, and are the place for region- or product-specific remarks
- Every `report summary` section now carries a short explanation of what the stage did. The prose is generic across regions and datasets; anything specific belongs in a `--note`
- The `report summary` Mark-duplicates section gains a **Duplicate group sizes** table: how many groups hold 2, 3, … profiles, with one row per distinct size up to 10 and an `11+` row for the tail
- `summary_data.sh` now gives each page a human-readable title and product-specific notes, defined per stem by `title_for` / `notes_for` near the top of the script

### Changed
- The `report summary` Deduplication stages are now also compared against the **cleaned** data they actually ran on, not only the original: their tables gain `Cleaned`, `% of cleaned` and `Deleted (cleaned)` columns, taken from the last cleaning stage present (Filter, else Drop all-NA, else Drop bad QC). When no cleaning stage ran, the columns are omitted
- The Mark-duplicates "Duplicate profiles" row now reports its share under the percentage columns and leaves the `Deleted` cells blank, since that stage removes nothing (it previously printed the share in the `Deleted` column)

## [0.17.0] - 2026-07-15

### Added
- `report summary` subcommand: assembles a single Markdown (default) or HTML (`--format html`) page for one file stem from the per-stage TSV reports the pipeline already produced. Given a stem it auto-locates the section source files under `--report-dir` (default `report`) and `--out-dir` (default `output`), namely File summary (header YAML report), Conversion, Cleaning (Drop bad QC / Drop all-NA / Filter by region), and Deduplication (Mark duplicates / Remove duplicates), and skips any section whose file is absent. Stage tables show platforms/profiles/observations with `% of original` and `Deleted` columns relative to the Conversion baseline; the Mark-duplicates section additionally splits duplicates into within-platform (a `dup_group` confined to one platform) and across-platform (spanning two or more) from the markdup `.dups.tsv`. Output goes to `-o/--output` or stdout
- `summary_data.sh` helper script: builds one `report summary` page per *(region, product)* unit for the Arctic, Baltic, and Mediterranean, reading reports from `-r/--report` (default `report`) and the markdup `.dups.tsv` from `-o/--out` (default `output`), writing pages to `-d/--dest` (default `summary`) in `-f/--format` `md` or `html`. A stem with no reports is skipped

## [0.16.0] - 2026-07-14

### Changed
- `convert_data.sh` now parallelises **per unit**, one worker per *(region, product)*, instead of per region. Each region's three products are its regional NRT, the Global (GL), and CORA, so there are 9 units across the three regions. Each unit runs its own convert → merge → header → merge-header chain in order. Pass `--by-region` for the previous per-region grouping (its three products in order), or `--sequential` for no parallelism
- `convert_data.sh`'s `-t/--threads` default drops from `10` to `2`, since up to 9 units may now run at once (each `ctddump` call within a unit still uses this many worker threads). The refactor from hard-coded per-region functions to a generic per-unit pipeline is verified command-identical to the previous script for both `process` and `report`

## [0.15.0] - 2026-07-14

### Changed
- Reworked the helper-script directory layout. The source NetCDF tree is now `source/` (was `input/`; the `-s/--src` default in `download_data.sh`/`convert_data.sh`) and the first-stage Parquet dir is `output/convert/` (was `output/parquet/`), so each `output/` sub-directory matches a command name. Summary reports move out of `output/` into a top-level `report/` sibling, selectable with a new `-r/--report DIR` option (default `report`) on `convert_data.sh`/`clean_data.sh`/`dedup_data.sh`
- The `report/` tree mirrors `output/` minus the regional sub-directories: `convert_data.sh` now writes Parquet-data summaries to `report/convert/` and header (YAML) summaries to `report/header/` (previously both landed together in `output/report/convert/`), and `clean_data.sh` now summarises **every** stage into `report/clean/{dropqc,dropna,filter}` (previously only the final `filter` output), interleaved into its `all` chain like `dedup_data.sh`'s per-stage reports (`report/dedup/{markdup,dedup}`)

## [0.14.0] - 2026-07-14

### Added
- `convert_data.sh`, `clean_data.sh`, and `dedup_data.sh` accept `--chunk-rows N`, which exports `CTDDUMP_CHUNK_ROWS` for every `ctddump` process the script launches: a per-run knob to trade memory for Parquet row-group count without editing files. Omitting it keeps `ctddump`'s built-in default, and a value already in the environment is respected. The resolved value is shown in each script's configuration block and `--help`
- "Environment variables" section in the Configuration docs documenting the three tuning variables `ctddump` respects (`CTDDUMP_CHUNK_ROWS`, `POLARS_MAX_THREADS`, `RUST_MIN_STACK`), what each does and its default, with pointers from the Technical notes and Helper scripts pages

## [0.13.0] - 2026-07-14

### Added
- "Technical notes" documentation page: a plain-English, symptom/why/fix summary of the non-obvious problems encountered while building `ctddump`: streaming and memory use, the Polars parallel-op memory leak and multi-row-group slice-pushdown bug, the `markdup` chunk-alignment crash, batch threading (worker stack size, pinning Polars' internal threads, largest-first scheduling), `concat`'s per-platform streaming, empty-dataset tolerance, and the harmless HDF5 diagnostics

## [0.12.2] - 2026-07-13

### Changed
- `batch convert`/`batch header` schedule files **largest-first** and dispatch **one file per work-stealing unit** (`with_max_len(1)`), improving multi-threaded throughput on file sets with mixed sizes. Rayon weights every file equally and cannot split a single file across threads, so previously a large file scheduled late left the other workers idle waiting on it; starting the heavy files first lets the small ones backfill that tail. No change to output (files convert independently)

## [0.12.1] - 2026-07-13

### Fixed
- `markdup` no longer panics ("RecordBatch requires all its arrays to have an equal number of rows") and truncate its output on inputs with more than one Parquet row group (any file over `CTDDUMP_CHUNK_ROWS` rows, e.g. the merged regional files). A read slice spanning several input row groups collects into multi-chunk columns; the appended single-chunk `is_dup` column left the columns with mismatched chunk boundaries, which the batched Parquet writer rejects. The pass-2 DataFrame is now chunk-aligned before writing

## [0.12.0] - 2026-07-13

### Changed
- `clean_data.sh` and `dedup_data.sh` now parallelise **per file** by default (one worker per merged file, the finest granularity, each running its whole stage chain in order) instead of per region. Pass `--by-region` for the previous per-region grouping, or `--sequential` for no parallelism. `download_data.sh`/`convert_data.sh` are unchanged (per region)
- `ctddump batch` (convert/header) and `ctddump concat` (convert/header) now treat an empty match as a no-op. When a `--pattern` (or the default) matches no files, or the input directory is empty or absent, they print an informational message and write no output instead of erroring, so a workflow can reference a not-yet-available dataset
- The `convert_data.sh`/`clean_data.sh`/`dedup_data.sh` Baltic workflow now includes the Global (GL) product (`nrt_bo_gl`), matching the Arctic and Mediterranean. Copernicus does not yet publish Baltic GL data, so those steps currently produce nothing; the scripts skip any file with a missing input (with a note), so the run succeeds and picks up GL automatically once it is available

## [0.11.0] - 2026-07-12

### Added
- The helper scripts run the selected regions **in parallel** by default when more than one is chosen: one background worker per region, with log lines tagged `[region]`. Failures are collected and the script exits non-zero after reporting which region failed. Pass `--sequential` to process regions one at a time

### Changed
- Split `prepare_data.sh` into two scripts with clearer names and prerequisites: **`download_data.sh`** (`login`, `download`; needs only the `copernicusmarine` toolbox) and **`convert_data.sh`** (`process`, `report`; needs only `ctddump`). `download_data.sh` fetches into `-s/--src` (default `input`); `convert_data.sh` writes its summaries to `output/report/convert/` (was `output/report/prepare/`). The pipeline now reads download → convert → clean → dedup

### Removed
- `scripts/prepare_data.sh` (replaced by `download_data.sh` + `convert_data.sh`)

## [0.10.0] - 2026-07-12

### Added
- The helper scripts (`prepare_data.sh`, `clean_data.sh`, `dedup_data.sh`) take command-line options in place of environment variables: `-t`/`--threads`, `-s`/`--src`, `-o`/`--out`. Options may appear anywhere on the command line and accept both `--out DIR` and `--out=DIR` forms
- The helper scripts print the resolved configuration and ask for a `y/N` confirmation before running; `-y`/`--yes` skips the prompt (required in non-interactive shells, which otherwise abort with a hint). Each step is announced with a timestamp so the currently running process is visible
- "Helper scripts" documentation page describing the three-phase pipeline (prepare → clean → dedup), the shared command/region/option interface, the confirmation prompt, and each script's commands and output layout

### Changed
- The helper scripts default to reading source NetCDF from `input/` and writing outputs to `output/` (run from a single working directory), replacing the previous `../source_data/ctddump/netcdf` and `../process_data/ctddump` defaults; the regional workflow docs use the same layout

### Removed
- The helper scripts no longer read the `THREADS`, `SRC`, and `OUT` environment variables; use the `-t`/`-s`/`-o` options instead

## [0.9.0] - 2026-07-11

### Added
- `markdup` subcommand: mark duplicate profiles with an `is_dup` column and write a TSV listing the duplicated profiles. Duplicates are decided by `profile_timestamp` (date only by default), `longitude`, and `latitude` (3-decimal rounding by default), across platforms. The timestamp format (`--time-format`), rounding precision (`--decimals`), and rounding mode (`--round-mode`) are configurable
- `dedup` subcommand: remove duplicate profiles, keeping the one with the most observations (ties broken by first appearance). Re-derives the same key as `markdup` (same options); resets `is_dup` to `false` when the column is present
- `report parquet`: when an `is_dup` column is present, the report adds duplicate counts: `dup_profiles` at the global/platform levels and the `is_dup` flag at the profile level
- `scripts/dedup_data.sh`: helper that de-duplicates the cleaned Parquet outputs of `clean_data.sh` in four steps (`markdup`, `report`, `dedup`, `report`), writing reports to `$OUT/report/dedup/{markdup,dedup}/`
- The regional workflow docs (Arctic, Baltic, Mediterranean) gain a "Data de-duplication" section

### Fixed
- **Critical:** `filter`, `dropqc`, and `dropna` produced corrupt output on any Parquet input with more than one row group (e.g. a `concat` output over ~1M rows): Polars 0.43's parallel Parquet reader mishandles `slice` pushdown across row groups, so every streamed chunk read rows from the *first* row group only. The streaming scans now disable the parallel reader (`ParallelStrategy::None`), which slices correctly; single-row-group inputs were unaffected

## [0.8.1] - 2026-07-11

### Fixed
- `scripts/prepare_data.sh`: remove a stray `W` line (introduced in v0.8.0) that made the script exit immediately with `W: command not found` under `set -e`

## [0.8.0] - 2026-07-11

### Added
- `dropqc` subcommand: drop whole profiles flagged bad by their profile-level QC: a profile is kept only if both `time_qc` and `position_qc` are `"1"` (OK) or missing (an absent QC variable or the NA byte `-128`, both stored as `""`). Missing QC is kept on purpose so files that ship no profile-level QC are not discarded. Works on Parquet files and streams one row group at a time so peak memory stays bounded
- `scripts/clean_data.sh`: helper that cleans the merged Parquet outputs of `prepare_data.sh` in four steps: `dropqc`, `dropna`, `filter` (region bounding box with excluded sub-areas for the Baltic and Mediterranean), and `report`. It writes its reports to `$OUT/report/clean/`
- The regional workflow docs (Arctic, Baltic, Mediterranean) gain a "Data cleaning" section covering the `dropqc`/`dropna`/`filter`/`report` pipeline

### Changed
- `scripts/prepare_data.sh` now writes its reports to `$OUT/report/prepare/` (was `$OUT/report/`), leaving `$OUT/report/clean/` for `clean_data.sh`

## [0.7.0] - 2026-07-11

### Added
- `dropna` subcommand: drop whole profiles that are entirely NA (null/NaN) in any of `temp`/`psal`/`pres`: a profile is kept only if each parameter has at least one valid observation. Works on Parquet files in two streaming passes so peak memory stays bounded and the result is independent of chunking

## [0.6.0] - 2026-07-11

### Added
- `filter` subcommand: keep (`--mode include`, default) or drop (`--mode exclude`) whole profiles by a geographic bounding box (`--min-lon`/`--max-lon`/`--min-lat`/`--max-lat`, inclusive edges; NaN positions treated as outside). Works on Parquet files and streams one row group at a time so peak memory stays bounded

### Changed
- `scripts/prepare_data.sh` and the regional workflow pages now generate parquet reports at the `platform` level instead of `global`

## [0.5.0] - 2026-07-10

### Added
- `report` subcommand: summarise a Parquet data file or a YAML header file as a text report (TSV, plain text, or JSON), to a file or stdout
  - `report parquet --level global|platform|profile`: profile/observation counts, per-profile "good" QC counts, missing-value counts, min/max/mean of `temp`/`psal`/`pres`, and the `longitude`/`latitude` bounding box (global/platform levels)
  - `report yaml`: per source file, core-column presence flags and an `extra_params` list of auto-detected non-core measurement parameters: biogeochemical/biological and other (DOXY, FLU2, TUR3, CNDC, …)
- `scripts/prepare_data.sh`: a `report` stage summarising the merged outputs (and `all` now runs download → process → report); the regional workflow pages gain a matching report step

## [0.4.3] - 2026-07-09

### Added
- `RELEASING.md` documenting the release procedure; `README.md` and `CLAUDE.md` now point to it
- Link to the documentation website in `README.md`

## [0.4.2] - 2026-07-09

### Added
- MIT License (`LICENSE`, `license = "MIT"` in `Cargo.toml`, and a README section)

## [0.4.1] - 2026-07-09

### Added
- Project documentation website built with mdBook and auto-deployed to GitHub Pages (<https://aiqc-hub.github.io/ctddump/>): introduction, installation, a page per command, configuration and output-schema reference, and end-to-end regional workflows for the Arctic, Baltic, and Mediterranean seas
- `scripts/prepare_data.sh`: a single runnable data-preparation pipeline (download → convert → merge → header export → merge) built from reusable shell functions, replacing the ad-hoc `data_preparation.md`

## [0.4.0] - 2026-07-09

### Added
- `concat convert --no-pres-sort`: sort without `pres`, keeping each profile's observations in their original source order instead of reordering by pressure
- `concat convert --keep-na-pres`: retain rows whose `pres` is null/NaN
- `concat convert --threads N`: renumber platform ranges in parallel (default: all cores; `--threads 1` selects the sequential, lowest-memory path)
- `CTDDUMP_CHUNK_ROWS` environment variable to tune the streaming chunk / platform-range size

### Changed
- `convert`, `batch convert`, and `concat convert` now stream data in bounded memory (chunked Parquet row groups for conversion and contiguous `platform_code` ranges for `concat`) instead of materializing the full dataset, greatly reducing peak memory on large inputs (output is data-identical; only the on-disk row-group layout changes)
- `concat convert` now drops rows with missing (null/NaN) `pres` by default; pass `--keep-na-pres` to retain them

### Fixed
- Unbounded memory growth in `batch` mode caused by a Polars 0.43.1 parallel-operation leak; batch RSS is now a small constant regardless of file count
- NRT AR/MO files that ship `DEPH` instead of `PRES` now derive `pres` correctly via conversion (previously both `pres` and `deph` could be all-NaN)
- `batch` mode worker stack overflow and thread over-subscription on large files

## [0.3.0] - 2026-05-26

### Added
- `concat convert` command: merge Parquet files from a directory tree into a single file with optional `profile_no` / `observation_no` renumbering (on by default)
- `concat header` command: merge header YAML files into a single YAML file; errors on duplicate keys
- CI workflow: runs tests on push/PR to `main` (GitHub Actions)
- README.md

### Changed
- `concat` is now a subcommand group (`concat convert`, `concat header`) for consistency with `batch`

## [0.2.0] - 2026-05-25

### Added
- `batch convert` command: recursive, multi-threaded NetCDF → Parquet conversion
- `batch header` command: recursive, multi-threaded NetCDF → YAML conversion
- `header` command: single-file NetCDF → YAML metadata extraction
- `--pattern` option on all `batch` subcommands for filename-based file selection (glob, per-subcommand default)
- `--output`, `--threads` options on all `batch` subcommands
- All config fields exposed as individual CLI flags on `convert` and `batch convert`; priority: built-in default < `--config` file < CLI flags
- `profile_longitude` / `profile_latitude` columns in NRT output (from `PRECISE_*` or expanded `DEPLOY_*`)
- Unit tests for pure logic functions (no fixture files required)

### Changed
- QC flag columns changed from `i8` to `String`; non-numeric codes (e.g. `"A"`, `"B"`) are preserved; missing values become `""`
- Source tree reorganised: `src/netcdf/` → `src/convert/`; header modules moved to `src/header/`
- NRT and CORA converters unified into single modules with TOML config files

## [0.1.0] - 2026-05-01

Initial import.

[Unreleased]: https://github.com/AIQC-Hub/ctddump/compare/v0.43.1...HEAD
[0.43.1]: https://github.com/AIQC-Hub/ctddump/compare/v0.43.0...v0.43.1
[0.43.0]: https://github.com/AIQC-Hub/ctddump/compare/v0.42.1...v0.43.0
[0.42.1]: https://github.com/AIQC-Hub/ctddump/compare/v0.42.0...v0.42.1
[0.42.0]: https://github.com/AIQC-Hub/ctddump/compare/v0.41.0...v0.42.0
[0.41.0]: https://github.com/AIQC-Hub/ctddump/compare/v0.40.0...v0.41.0
[0.40.0]: https://github.com/AIQC-Hub/ctddump/compare/v0.39.0...v0.40.0
[0.39.0]: https://github.com/AIQC-Hub/ctddump/compare/v0.38.0...v0.39.0
[0.38.0]: https://github.com/AIQC-Hub/ctddump/compare/v0.37.2...v0.38.0
[0.37.2]: https://github.com/AIQC-Hub/ctddump/compare/v0.37.1...v0.37.2
[0.37.1]: https://github.com/AIQC-Hub/ctddump/compare/v0.37.0...v0.37.1
[0.37.0]: https://github.com/AIQC-Hub/ctddump/compare/v0.36.0...v0.37.0
[0.36.0]: https://github.com/AIQC-Hub/ctddump/compare/v0.35.0...v0.36.0
[0.35.0]: https://github.com/AIQC-Hub/ctddump/compare/v0.34.1...v0.35.0
[0.34.1]: https://github.com/AIQC-Hub/ctddump/compare/v0.34.0...v0.34.1
[0.34.0]: https://github.com/AIQC-Hub/ctddump/compare/v0.33.0...v0.34.0
[0.33.0]: https://github.com/AIQC-Hub/ctddump/compare/v0.32.1...v0.33.0
[0.32.1]: https://github.com/AIQC-Hub/ctddump/compare/v0.32.0...v0.32.1
[0.32.0]: https://github.com/AIQC-Hub/ctddump/compare/v0.31.0...v0.32.0
[0.31.0]: https://github.com/AIQC-Hub/ctddump/compare/v0.30.1...v0.31.0
[0.30.1]: https://github.com/AIQC-Hub/ctddump/compare/v0.30.0...v0.30.1
[0.30.0]: https://github.com/AIQC-Hub/ctddump/compare/v0.29.0...v0.30.0
[0.29.0]: https://github.com/AIQC-Hub/ctddump/compare/v0.28.0...v0.29.0
[0.28.0]: https://github.com/AIQC-Hub/ctddump/compare/v0.27.0...v0.28.0
[0.27.0]: https://github.com/AIQC-Hub/ctddump/compare/v0.26.1...v0.27.0
[0.26.1]: https://github.com/AIQC-Hub/ctddump/compare/v0.26.0...v0.26.1
[0.26.0]: https://github.com/AIQC-Hub/ctddump/compare/v0.25.0...v0.26.0
[0.25.0]: https://github.com/AIQC-Hub/ctddump/compare/v0.24.2...v0.25.0
[0.24.2]: https://github.com/AIQC-Hub/ctddump/compare/v0.24.1...v0.24.2
[0.24.1]: https://github.com/AIQC-Hub/ctddump/compare/v0.24.0...v0.24.1
[0.24.0]: https://github.com/AIQC-Hub/ctddump/compare/v0.23.0...v0.24.0
[0.23.0]: https://github.com/AIQC-Hub/ctddump/compare/v0.22.1...v0.23.0
[0.22.1]: https://github.com/AIQC-Hub/ctddump/compare/v0.22.0...v0.22.1
[0.22.0]: https://github.com/AIQC-Hub/ctddump/compare/v0.21.1...v0.22.0
[0.21.1]: https://github.com/AIQC-Hub/ctddump/compare/v0.21.0...v0.21.1
[0.21.0]: https://github.com/AIQC-Hub/ctddump/compare/v0.20.0...v0.21.0
[0.20.0]: https://github.com/AIQC-Hub/ctddump/compare/v0.19.0...v0.20.0
[0.19.0]: https://github.com/AIQC-Hub/ctddump/compare/v0.18.0...v0.19.0
[0.18.0]: https://github.com/AIQC-Hub/ctddump/compare/v0.17.0...v0.18.0
[0.17.0]: https://github.com/AIQC-Hub/ctddump/compare/v0.16.0...v0.17.0
[0.16.0]: https://github.com/AIQC-Hub/ctddump/compare/v0.15.0...v0.16.0
[0.15.0]: https://github.com/AIQC-Hub/ctddump/compare/v0.14.0...v0.15.0
[0.14.0]: https://github.com/AIQC-Hub/ctddump/compare/v0.13.0...v0.14.0
[0.13.0]: https://github.com/AIQC-Hub/ctddump/compare/v0.12.2...v0.13.0
[0.12.2]: https://github.com/AIQC-Hub/ctddump/compare/v0.12.1...v0.12.2
[0.12.1]: https://github.com/AIQC-Hub/ctddump/compare/v0.12.0...v0.12.1
[0.12.0]: https://github.com/AIQC-Hub/ctddump/compare/v0.11.0...v0.12.0
[0.11.0]: https://github.com/AIQC-Hub/ctddump/compare/v0.10.0...v0.11.0
[0.10.0]: https://github.com/AIQC-Hub/ctddump/compare/v0.9.0...v0.10.0
[0.9.0]: https://github.com/AIQC-Hub/ctddump/compare/v0.8.1...v0.9.0
[0.8.1]: https://github.com/AIQC-Hub/ctddump/compare/v0.8.0...v0.8.1
[0.8.0]: https://github.com/AIQC-Hub/ctddump/compare/v0.7.0...v0.8.0
[0.7.0]: https://github.com/AIQC-Hub/ctddump/compare/v0.6.0...v0.7.0
[0.6.0]: https://github.com/AIQC-Hub/ctddump/compare/v0.5.0...v0.6.0
[0.5.0]: https://github.com/AIQC-Hub/ctddump/compare/v0.4.3...v0.5.0
[0.4.3]: https://github.com/AIQC-Hub/ctddump/compare/v0.4.2...v0.4.3
[0.4.2]: https://github.com/AIQC-Hub/ctddump/compare/v0.4.1...v0.4.2
[0.4.1]: https://github.com/AIQC-Hub/ctddump/compare/v0.4.0...v0.4.1
[0.4.0]: https://github.com/AIQC-Hub/ctddump/compare/v0.3.0...v0.4.0
[0.3.0]: https://github.com/AIQC-Hub/ctddump/compare/v0.2.0...v0.3.0
[0.2.0]: https://github.com/AIQC-Hub/ctddump/compare/v0.1.0...v0.2.0
[0.1.0]: https://github.com/AIQC-Hub/ctddump/releases/tag/v0.1.0
