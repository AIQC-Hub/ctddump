# Report back from ctddump: the merges 0.41 missed, the stored order, and the passes the files do not describe (2026-12-02)

For the nrtqc-diff session. This answers `handoff_ctddump_missed_merges.md`
("What comes back") and `handoff_ctddump_direction_errors.md` (see
[Passes the files do not describe](#passes-the-files-do-not-describe)).

> ctddump 0.42.0 is released. The per-product counts are from the server run of
> 0.42.0 on all eight products, rerun from `convert` (output in
> `/scratch/data/aiqc_v2/ctddump/`; the 0.41 output is kept in
> `dedup/markdup_old/`). The tuning of the two new tests and the merge test
> used local reruns of `markpass` (see "How the numbers were made").

## Pin to this release

| | |
|---|---|
| Version | ctddump 0.42.0 (released 2026-12-02; crates.io and GitHub Release) |
| Version DOI | 10.5281/zenodo.24760089 (https://zenodo.org/records/24760089) |
| Concept DOI | 10.5281/zenodo.24091418 (always the latest version) |
| Replaces | 0.41.0 |

0.42 changes `convert` in one way: `direction` is null when the file has no
direction variable (a fill cell stays `""`). Everything else up to the merge is
that of 0.41, so with the same source files every `profile_no` stays the same
and the labels file's numbering holds. The server run confirms it: in all
eight products the cleaned, de-duplication-marked files of 0.41 and 0.42 have
the same profiles (`platform_code`, `profile_no`), the same number of rows in
each, and the same `is_dup`. The other changes are in `markpass`, `markpres`'s
reports and the summary pages. The chain has to be rerun from `convert`.

## Request 1: the source order columns

`markpass` (and `droppres`, its drop mode) now keep these two columns; the
cleaned, de-duplicated files and everything after them carry them:

| Column | Type | Meaning |
|---|---|---|
| `src_profile_no` | UInt32 | The record's `profile_no` in the per-file Parquet, before `concat` renumbers |
| `src_observation_no` | UInt32 | The level's position in that record as the source file stores it |

They stay where the merge puts them (after the other columns, before
`cast_pass` and `mixed_by` when there is no `direction`; `cast_pass` and
`mixed_by` follow `direction` otherwise). Sort by `filename`, `src_profile_no`,
`src_observation_no` for the stored order. A record that `markpres` split into
a downcast and an upcast keeps its own numbers in both profiles: the downcast
holds levels 1 to k and the upcast k+1 to n (tested on a full cast of 447
levels: 1 to 300 and 301 to 447, one `src_profile_no`). `upcast_outcome`,
`is_upcast`, `src_direction` and `src_pass` are still removed. `markdup`,
`dedup` and `sqlite` choose their columns by name, so their results do not
change; `sqlite` does not export the two columns unless asked with `--add`.

## Request 2: why 0.41 missed them

On the even merges the handoff names, the `zigzag` test measured runs of 3 to
9 levels: under its 10-level minimum. The smoothness was usually within the
limit (0.03 to 0.5):

| Profile | Longest run (temp / psal) | Smoothness (temp / psal) |
|---|---|---|
| 58C7:369 | 4 / 7 | 0.50 / 0.88 |
| ARH170117:166, EXEC004A:3765 | 5 / 5 | 0.38 / 0.43 |
| RIB1510005:40 | 3 / 3 | 0.51 / 0.51 |
| RIB1510007:41 | 8 / 9 | 0.03 / 0.03 |
| STO0801049:92 | 9 / 8 | 0.15 / 0.06 |
| JWXY:272, 329, 323 | 7, 7, 5 / 7, 7, 6 | 0.47 to 0.58 / 0.23 to 0.45 |
| LCLJ:318 | 8 / 5 | 0.64 / 0.42 |

So the run length decides, as in short profiles and uneven merges a strict
alternation never lasts. Lowering the minimum was not the fix: an uneven merge
(58C7:369 has a high-salinity level every 3 or 4 levels) has no long
alternation at any length, and the dense kind has none at all.

## The two new tests

Both use only the values and pressures in the file, never QC flags, and
neither runs on `up` profiles (one upcast is one stored pass that the `stored`
test has seen; run on them, `branches` marked about 350 glider climbs of
FMCY, FGTO and FNCM per Mediterranean product). `mixed_by` names them after
`stored`, `repeat`, `zigzag`.

### Test 4, `branches`: two passes in any interleave

Two passes merged by pressure lie on an upper and a lower smooth branch,
whether they alternate level by level or one pass has two or three levels for
each of the other. Run on temperature and on salinity apart:

1. Around each level, a straight line is fitted to the 7 levels (least squares
   against pressure). The level goes to the upper branch when its offset from
   the line is above the midpoint between the largest and smallest offset in
   the window, else to the lower.
2. Each level's offset from the interpolation between its two neighbours in
   the same branch is computed once over the profile.
3. In windows of 40 levels (every 10 levels, and the last; the whole profile
   when shorter, from 15 levels), a window qualifies when
   - the separation (median offset of the upper branch minus that of the
     lower) is at least 0.02 and at least twice the data's resolution,
   - the roughness (median branch offset) is at most 0.1 of the separation,
   - at least 45% of the level-to-level steps change branch.

This is the handoff's method with two changes, both from the tuning:

- **The midpoint, not the mean.** A mean leans to the pass with more levels,
  so in a 1:2 merge the levels of the larger pass fall on both sides of it. In
  the prototype (whole labels file, same thresholds) the mean found one
  labelled merge fewer (17 against 18) and marked more single-cast labels (5
  against 3).
- **The line before the midpoint.** Without it, a smooth cast with uneven
  steps in a gradient, or a profile interpolated onto a 1 dbar grid (straight
  between kinks), splits into two "branches" with zero roughness. That marked
  about 1,000 more profiles in Arctic NRT GL alone (DBFP 200, DBLK 112, DESI
  100, OHLV 99, TFEA 79). With the line, merges only 0.01 apart (under the
  minimum) are never marked (prototype), and fewer singles are (0.59% of the
  sampled singles against 0.78% without it), at the cost of uneven merges only
  0.02 apart (see the merge test).
- **Windows.** The whole-profile measure missed partial merges; the windowed
  one reports the qualifying window with the smallest ratio.

Settings (all options): `--branches-trend-levels 7`, `--branches-window 40`,
`--branches-step 10`, `--branches-min-levels 15`, `--branches-min-sep 0.02`,
`--branches-max-ratio 0.1`, `--branches-min-switch 0.45`.

### Test 5, `dense`: three or more passes binned together

The dense LCLJ and 58C7 merges hold two or three salinity tracks only 0.01 to
0.03 apart, one to three steps of the data's 0.01 resolution: from the values
alone they are noise, and their roughness per level is no higher than the
platform's clean casts (ratio 0.94 to 1.0). What gives them away is the
pressures: about 5 levels per dbar where the platform's casts have about 2,
on irregular steps (merged passes at independent phases). A profile is marked
when

- it has at least 40 distinct pressures,
- its density (distinct pressures per dbar of span) is at least 1.5 times its
  platform's median density,
- its pressure steps are irregular: the median, over windows of 20 steps
  (every 10), of the steps' coefficient of variation is at least 0.5.

The platform's median is over its `down` profiles in the same file (after
tests 1 to 4) with at least 20 distinct pressures over at least 5 dbar;
platforms with fewer than 20 such profiles are not tested. Only distinct
pressures count, as repeated pressures are the `repeat` test's.

Why both conditions: density alone (twice the median) marks about 40,000
profiles, mostly platforms that store some casts in finer bins than others
(TFEA and SHIP have a median of 0.2 levels per dbar, so a 1 dbar cast reads as
five times denser), but those step on a regular grid (irregularity near 0).
The labelled dense merges have irregularity 0.55 to 0.99 against 0.2 to 0.4 for
their platforms' casts. Counting all pressures instead of distinct ones also
marked casts stored with every pressure twice (FNFP, DBLK, OYTJ, IQSU).

This is the one test whose answer depends on other profiles: the same profile
can be marked in a whole product and not in a subset of it.

Settings (all options): `--dense-min-ratio 1.5`, `--dense-min-irregularity 0.5`,
`--dense-min-levels 40`, `--dense-min-profiles 20`.

### In the reports

`--pass-report`: the summary TSV gains the settings and `n_branches`,
`n_dense`; the platforms TSV `n_branches`, `n_dense`, `n_density_base`,
`density_median`; the profiles TSV, per up or mixed profile,
`branches_temp_sep`, `branches_temp_ratio`, `branches_temp_switch`, the same
for `psal`, `n_pres`, `density`, `density_ratio` and `gap_irregularity`. The
summary page's Mark passes tables gain "Mixed: two branches" and "Mixed: dense
passes".

## Results against the labels file

All 234 rows matched the 0.41 output on `ctddump_stem`, `platform_code`,
`profile_no`, checked with `profile_timestamp` and `filename` (and the level
count). Per row, the 0.41 and 0.42 marks are in
`docs/missed_merges_check/labels_final.tsv`. The server run gives the same
0.42 marks on all 234 rows but one: FMCY:9622 (id 167, `mixed` in 0.41 by
`zigzag`) stays `zigzag` alone, where the local rerun had added test names
(see "How the numbers were made"). The tables below are the server's.

| Label | Rows | Marked in 0.41 | Marked in 0.42 |
|---|---:|---:|---:|
| `M` | 22 | 0 | **20** |
| `M?` | 10 | 0 | 6 |
| `U` | 6 | 0 | 1 |
| `ok`, group `clean` | 6 | 0 | **0** |
| `ok`, group `mixed` | 6 | 6 | 6 |
| `check` | 5 | 5 | 5 |
| `G`, `N`, `R`, `H`, `S`, `B`, `I`, `P` | 179 | 1 (R, `stored`) | 7 (6 new) |

### Every `M`

| id | Profile | 0.42 | Note |
|---|---|---|---|
| 1 | nrt_ar_ar 58C7:617 | `branches` | psal separation 0.55, ratio 0.03 |
| 2 | cora_bo ARH170117:166 | `branches` | 0.33, 0.018 |
| 3 | cora_bo EXEC004A:3765 | `branches` | the same data as id 2 |
| 10 | cora_ar JWXY:272 | `branches` | |
| 11 | nrt_ar_ar LADU5:156 | `branches+dense` | |
| 12 | cora_ar LCLJ:19 | `branches` | |
| 13 | nrt_bo_bo RIB1510005:40 | `branches` | |
| 14 | nrt_bo_bo RIB1510007:41 | `branches` | |
| 15 | nrt_bo_bo ROS1727:5 | `branches` | |
| 17 | cora_bo STO0801049:92 | `branches` | |
| 42 | nrt_bo_bo SJY1:344 | **not marked** | weaker branches: smooth enough (psal separation 0.15, ratio 0.065 in the best window) but only 36% of steps change branch (45% needed); density 0.78 of the platform's (prototype measures) |
| 122 | cora_ar LCLJ:1188 | `branches+dense` | density 2.5 times the platform's, irregularity 0.55 |
| 140 | nrt_ar_ar 58C7:138 | `branches+dense` | |
| 151 | nrt_ar_ar LCLJ:1068 | `branches+dense` | |
| 201 | nrt_ar_ar LCLJ:944 | `branches+dense` | |
| 203 | nrt_ar_ar LCLJ:1917 | `dense` | |
| 205 | nrt_ar_ar LCLJ:882 | `branches+dense` | |
| 207 | nrt_ar_ar 3YAR:1049 | **not marked** | one high salinity level every 5 to 10 levels, 0.02 to 0.1 above the rest: the branches are too rough (psal separation 0.05, ratio 0.20 in the best window; prototype measures), density 1.22 times the platform's |
| 214 | nrt_ar_ar 58C7:369 | `dense` | density 1.59, irregularity 0.51; `branches` ratio 0.11, just over |
| 215 | nrt_ar_ar 58C7:132 | `branches+dense` | |
| 227 | nrt_ar_ar JWXY:329 | `branches` | |
| 229 | nrt_ar_ar JWXY:323 | `branches` | |

LCLJ:318, 335 and 758 (in the handoff, not in the file) are all
`branches+dense`.

### Each `M?` and `U`

| id | Label | Profile | 0.42 |
|---|---|---|---|
| 98 | M? | nrt_ar_ar 58JR:923 | not marked |
| 102 | M? | nrt_ar_gl CGDT:1231 | not marked |
| 139 | M? | cora_ar 3YAR:488 | `branches` |
| 202 | M? | nrt_ar_ar LCLJ:482 | `branches` |
| 204 | M? | nrt_ar_ar LCLJ:939 | `branches+dense` |
| 206 | M? | nrt_ar_ar 3YAR:1016 | not marked |
| 208 | M? | nrt_ar_ar 3YAR:636 | `branches` |
| 210 | M? | nrt_ar_ar 3YAR:297 | `branches` |
| 226 | M? | nrt_ar_ar JWXY:6 | `dense` |
| 246 | M? | nrt_ar_ar 58JR:7759 | not marked |
| 16 | U | cora_bo SJYKFF4:93 | `branches` |
| 135 | U | nrt_bo_bo VIB3723-1:470 | not marked |
| 153 | U | nrt_ar_gl NRUO:279 | not marked |
| 209 | U | nrt_ar_ar 3YAR:313 | not marked |
| 252 | U | nrt_ar_gl OCL0077:35 | not marked |
| 255 | U | nrt_ar_gl OCL0077:6 | not marked |

### The single-cast labels marked

| id | Label | Profile | 0.42 | What the test saw |
|---|---|---|---|---|
| 91 | B | nrt_ar_ar TOP-1:3 | `branches` | separation 1.1, ratio 0.15 in one window: the broken values form a second branch |
| 142 | G | nrt_bo_bo DMU1001:98 | `branches` | psal separation 0.11, ratio 0.04 |
| 115 | H | nrt_bo_bo FYN6100014:490 | `branches` | the top 4 dbar flip between two flat salinities 0.04 to 0.05 apart (17.83 and 17.87/17.88): what two passes through a mixed layer look like |
| 146 | H | nrt_bo_bo FYN6100052:196 | `branches` | as id 115 (ratio 0: both branches flat) |
| 47 | N | nrt_bo_bo STR0802008:208 | `branches` | psal separation 0.12, ratio 0.06 |
| 29 | P | nrt_bo_bo DMU444:100 | `branches` | the periodic one-level dropouts form a sparse second branch (separation 0.07, ratio 0.01) |
| 165 | R | nrt_bo_bo DMU450:191 | `stored` | as in 0.41 |

All six new ones are Baltic NRT or the TOP-1 buoy, and all by `branches`;
`dense` marks none of the single-cast labels.

### The five `check` profiles

None changed (TFEA:2690 is now also `dense`). What set them off in 0.41:

- **DBFP:13225, TFEA:2690, VRBI2:609: the same cast stored twice in one
  profile**, the copy shifted in pressure and often rounded. In TFEA:2690 the
  level at 21.0 dbar reads 10.2797 and an extra level at 21.21 dbar reads
  10.27; the offset grows to about 1 dbar at depth. In DBFP:13225 a second
  series at 103.02, 104.035, 105.045 dbar repeats the value of the level 1 dbar
  above. In VRBI2:609 each pressure holds a 4-decimal value and a 2-decimal
  value lagged by one level. They overlap in a plot, but they are two series,
  and their lag makes real zigzags in gradients; `mixed` is right in the sense
  that the profile is not one clean pass. nrtqclib flags no density inversion
  on them because the copies are the same water.
- **SNGH:187**: a run of exactly the minimum 10 levels of salinity noise at
  0.01 resolution in a 1 dbar Baltic profile (offsets 0.02 to 0.06). A
  borderline zigzag, left as it is.
- **58GD:5029** (`stored`): one record of `CO_DMQCGL01_20200918_PR_CT`
  (`src_profile_no` 2), 74 levels on a 1 dbar grid from 2 to 76 dbar (45
  missing). In pressure order it is one smooth cast. In stored order the
  pressures jump about at random (51, 54, 15, 10, 46, 64, ...: 39 steps up
  and 34 down, no runs), so the levels look shuffled in the file rather than
  recorded as two passes. `stored` is right that the stored order is not one pass, but
  the profile holds one: sorting by pressure gives a clean cast. It is an
  error with `no_variable` (Baltic CORA has no direction variable).

The same "stored twice" pattern appears in random singles at exactly twice the
platform's density (FNFP, OW2252): a copy 0.01 to 0.04 dbar off with equal or
rounded values. `dense` counts only distinct pressures, so an exact copy at the
same pressures does not count, but a copy off by a few hundredths does. If
nrtqc-diff prefers these apart from merges of different passes, that would be
a sixth test (a profile whose levels pair up with near-equal values); say so.

## The extended merge test

Built in the same way as A20's: real single profiles (400 random `down`
profiles per product with 40 to 2,000 levels; every fourth, 799, as sources),
merged with copies of themselves with a known answer, and run through the real
`markpass` binary. Each merge sits on its own platform with two copies of its
source, so the platform's median density is the source's. Offsets `d` are
added to temperature and salinity alike.

- `r1`: two passes, the second shifted half a level (A20's case).
- `r2`, `r3`: ratio 1:2 and 1:3, the second pass every 2nd or 3rd level of the
  first, half a level off.
- `k3` to `k5`: 3 to 5 passes binned together at the profile's own pressure
  step (so they share pressures), offsets spread over `d`.
- `q3` to `q5`: 3 to 5 passes at independent random phases, pressures stored to
  0.1 dbar (as LCLJ's), offsets spread over `d`.

Share of merges marked (%), by any test and by the 0.41 tests alone:

| Merge | d | 0.42 | 0.41 tests | `repeat` | `zigzag` | `branches` | `dense` |
|---|---|---:|---:|---:|---:|---:|---:|
| 1:1 (`r1`) | 0.02 | 89 | 52 | 1 | 51 | 86 | 4 |
| | 0.05 | 100 | 100 | 1 | 99 | 98 | 4 |
| | 0.1 | 100 | 100 | 1 | 100 | 100 | 4 |
| 1:2 (`r2`) | 0.02 | 24 | 0 | 0 | 0 | 21 | 5 |
| | 0.05 | 91 | 1 | 0 | 0 | 90 | 5 |
| | 0.1 | 98 | 1 | 0 | 1 | 97 | 5 |
| 1:3 (`r3`) | 0.02 | 59 | 1 | 0 | 0 | 59 | 0 |
| | 0.05 | 90 | 9 | 0 | 9 | 89 | 0 |
| | 0.1 | 97 | 13 | 0 | 13 | 96 | 0 |
| 3 passes, shared pressures (`k3`) | 0.02 | 93 | 89 | 89 | 0 | 0 | 8 |
| | 0.05 | 99 | 97 | 95 | 5 | 2 | 8 |
| | 0.1 | 100 | 98 | 96 | 7 | 3 | 8 |
| 4 passes, shared (`k4`) | 0.02 | 93 | 88 | 88 | 0 | 1 | 8 |
| | 0.05 | 100 | 99 | 97 | 21 | 1 | 7 |
| | 0.1 | 100 | 99 | 97 | 35 | 1 | 8 |
| 5 passes, shared (`k5`) | 0.02 | 94 | 90 | 90 | 0 | 0 | 7 |
| | 0.05 | 100 | 98 | 98 | 6 | 1 | 8 |
| | 0.1 | 100 | 99 | 98 | 25 | 1 | 7 |
| 3 passes, own pressures (`q3`) | 0.02 | 78 | 32 | 32 | 0 | 0 | 60 |
| | 0.05 | 85 | 60 | 45 | 28 | 1 | 60 |
| | 0.1 | 86 | 60 | 44 | 28 | 1 | 61 |
| 4 passes, own pressures (`q4`) | 0.02 | 89 | 31 | 31 | 0 | 0 | 71 |
| | 0.05 | 97 | 85 | 67 | 53 | 1 | 70 |
| | 0.1 | 97 | 86 | 67 | 66 | 1 | 70 |
| 5 passes, own pressures (`q5`) | 0.02 | 94 | 39 | 39 | 0 | 0 | 74 |
| | 0.05 | 100 | 82 | 79 | 19 | 0 | 75 |
| | 0.1 | 100 | 88 | 80 | 46 | 1 | 74 |

**Singles marked:** 3 of the 799 source singles (0.4%) in the merge test. On
the real data, 19 of the 3,200 sampled singles (0.59%, all `down` in 0.41) are
marked by 0.42. The sample is random, so it holds real merges: LCLJ:464 and
58C7:134, 141 (`branches+dense`). Nine are `dense` alone on FNFP, FNOY, IQSU
and OW2252: the same cast stored twice, the copy a few hundredths of a dbar
off (see the `check` profiles). The other seven are `branches` alone (3YAR:384,
154, LADU5:199, 58HJ:236, SMHIBJORKHOLMEN:65, FKJB:3035, IKOD:1842).

Where it is weak: uneven merges only 0.02 apart (two steps of 0.01 data; 1:2
at 24%, 1:3 at 59%), and 3 passes whose pressures sit on few distinct values
(`dense` needs 40 distinct pressures; a third of `q3` sources are too short or
too coarse). `branches` does not find 3 to 5 passes (they are no longer two
branches); `dense` and `repeat` do.

## Counts per product

From the server run: the cleaned and de-duplication-marked data
(`dedup/markdup/<stem>.parquet`: inside the region box, after QC, every profile
kept), 0.42 against 0.41. The last column counts the `mixed` profiles left
after `dedup` (from `report/dedup/dedup/<stem>.parquet.tsv`).

| Product | Profiles | Mixed 0.41 | Mixed 0.42 | down to mixed | of which `branches` | `dense` only | mixed to down | Mixed 0.42, de-duplicated |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| Arctic NRT AR | 306,091 | 772 | 2,499 | 1,727 | 1,335 | 392 | 0 | 2,487 |
| Arctic NRT GL | 202,833 | 574 | 1,280 | 706 | 174 | 532 | 0 | 1,214 |
| Arctic CORA | 482,873 | 1,472 | 4,162 | 2,690 | 1,458 | 1,232 | 0 | 4,073 |
| Baltic NRT BO | 105,202 | 2,078 | 2,595 | 517 | 468 | 49 | 0 | 2,375 |
| Baltic CORA | 187,323 | 3,508 | 4,359 | 851 | 619 | 232 | 0 | 3,890 |
| Mediterranean NRT MO | 1,593 | 1 | 1 | 0 | 0 | 0 | 0 | 1 |
| Mediterranean NRT GL | 92,782 | 457 | 1,223 | 766 | 221 | 545 | 0 | 1,119 |
| Mediterranean CORA | 84,307 | 436 | 1,120 | 684 | 184 | 500 | 0 | 1,053 |

Tests 1 to 3 are unchanged, so nothing moves from `mixed` back to `down`, and
no profile enters or leaves `up`. The tests' counts (a profile can count under
several):

| Product | branches | dense |
|---|---:|---:|
| Arctic NRT AR | 1,791 | 1,257 |
| Arctic NRT GL | 393 | 621 |
| Arctic CORA | 2,187 | 2,202 |
| Baltic NRT BO | 1,018 | 89 |
| Baltic CORA | 1,067 | 317 |
| Mediterranean NRT MO | 0 | 0 |
| Mediterranean NRT GL | 325 | 672 |
| Mediterranean CORA | 287 | 626 |

The profile and observation counts do not change: `markpass` drops nothing in
keep mode.

The local rerun (on the 0.41 cleaned data) differed by a few profiles in some
products (Arctic NRT AR 2,482, Baltic NRT BO 2,589, Arctic CORA 4,163) and gave
the same in the three Mediterranean ones. The likely cause: in the pipeline
`markpass` runs before `dropna`, so it sees levels that `dropna` removes later,
while the local input had them removed already.
For the same reason, `report/clean/markpass/<stem>.summary.tsv` counts more
profiles than the table above (Arctic NRT AR 313,899): it includes the profiles
`dropna` removes.

## Passes the files do not describe

This answers `handoff_ctddump_direction_errors.md`. The rules are the ones
agreed with the user, as proposed in the handoff, with one addition: several
marks on a `down` or `up` profile is a warning.

### Telling a missing variable from a fill cell

`convert` now writes `direction` as null when the source file has no
`DIRECTION` variable (or one that cannot be read as a per-record mark), and
keeps `""` for a fill cell. `src_direction` follows it. The reports write the
two as `none` and `fill`: `direction.tsv`, the measures and order reports, and
the markpass profiles TSV. Data converted before 0.42 has `""` for both, which
`markpass` reads as `fill`. This is why the chain has to be rerun from `convert`.

`markpres --upcast-report` also writes
`report/convert/upcast/<stem>.direction_files.tsv`, with one row per source file
and platform: `filename`, `platform_code`, `direction_variable` (`yes`/`no`),
`n_records`, `n_a`, `n_d`, `n_u`, `n_fill`, `n_none`. The summary page's
Direction marks section gains a Files table built from it: files with and
without the variable, and the records holding a fill value.

The server's `direction_files.tsv` gives these files with and without the
variable. They agree with the header dumps, except that Arctic CORA has one
file fewer: `CO_DMQCGL01_19580725_PR_CT` has `N_LEVELS` 0, so it gives no rows.

| Product | Files | With `DIRECTION` | Without |
|---|---:|---:|---:|
| Arctic NRT AR | 204 | 0 | 204 |
| Arctic NRT GL | 560 | 557 | 3 (`GL_PR_CT_EXUD0060`, `EXUD0081`, `EXUD0095`) |
| Arctic CORA | 20,974 | 0 | 20,974 |
| Baltic NRT BO | 753 | 0 | 753 |
| Baltic CORA | 12,482 | 0 | 12,482 |
| Mediterranean NRT MO | 79 | 78 | 1 (`MO_PR_CT_29SO`) |
| Mediterranean NRT GL | 187 | 187 | 0 |
| Mediterranean CORA | 7,905 | 0 | 7,905 |

The records of the three products that have the variable, by mark (all the
converted records, before the region box and QC):

| Product | Records | `A` | `D` | `U` | fill | no variable |
|---|---:|---:|---:|---:|---:|---:|
| Arctic NRT GL | 753,991 | 16,760 | 597,641 | 138,937 | 8 | 645 |
| Mediterranean NRT MO | 1,655 | 84 | 505 | 0 | 0 | 1,066 |
| Mediterranean NRT GL | 433,306 | 26,057 | 342,785 | 64,462 | 2 | 0 |

The fill cells are in `GL_PR_CT_4901321` (5), `GL_PR_CT_CGJK` (1) and
`GL_PR_CT_SHIP` (2 in each of the two GL products). So the unmarked records
of the marked products are mostly missing variables, not fill cells. In the
cleaned data:
- **Mediterranean NRT MO:** all 1,044 unmarked profiles come from
  `MO_PR_CT_29SO`, which has no variable.
- **Arctic NRT GL:** 644 of the 649 unmarked profiles come from the three EXUD
  files. The other 5 are fill cells, all in `GL_PR_CT_4901321`.
- **Mediterranean NRT GL:** none.

### The columns

`markpass` adds two columns after `mixed_by`, each the same on every row of a
profile. The cleaned and de-duplicated files carry them, and `report parquet`
lists them at the profile level.

| Column | Values |
|---|---|
| `pass_severity` | `error`, `warning`, or `""` |
| `pass_reason` | the codes below, joined by `+` in this order; `""` with no severity |

| Severity | Code | When |
|---|---|---|
| `error` | `no_variable` | a `mixed` profile with a row from a file with no direction variable |
| `error` | `fill` | a `mixed` profile with a fill cell |
| `error` | `unknown` | a `mixed` profile with a `U` row |
| `error` | `one_mark` | a `mixed` profile whose rows all carry the same `A` or the same `D` |
| `error` | `several_marks` | a `mixed` profile whose rows carry two or more different marks (fill and no variable count as marks) |
| `warning` | `several_marks` | a `down` or `up` profile whose rows carry two or more different marks |
| `warning` | `against_order` | a `down` profile with an `A` row, or an `up` profile with a `D` row |
| `warning` | `up_unmarked` | an `up` profile with no `A` or `D` row (no variable, fill or `U`) |

Every `mixed` profile is an error with at least one reason. A `down` profile
with no mark or a `U` gets nothing.

### The reports

- **`report/clean/markpass/<stem>.summary.tsv`:**
  - `n_error`, `n_warning`;
  - `n_error_no_variable`, `n_error_fill`, `n_error_unknown`,
    `n_error_one_mark`, `n_error_several_marks`;
  - `n_warning_several_marks`, `n_warning_against_order`,
    `n_warning_up_unmarked`;
  - the same names with `platforms_` in place of `n_`: the platforms with at
    least one such profile.
- **`.platforms.tsv`:** the profile counts per platform.
- **`.profiles.tsv`:** the warned `down` profiles are now listed too.
  - Every listed profile has `pass_severity` and `pass_reason`.
  - Its `direction` column holds the marks on its rows (`A`, `D`, `U`, `fill`,
    `none`).
- **`report/dedup/dedup/<stem>.parquet.tsv`** (and every `report parquet`
  output): `error_profiles` and `warning_profiles` (global and platform
  levels).
- **Summary page, Mark passes:**
  - a new table, "Passes the direction marks do not describe": profiles, share
    and platforms by severity and reason;
  - the platforms table gains a Warnings column.

### Counts per product

From the server run. "Cleaned" is the cleaned, de-duplication-marked data
(every profile kept, as in the counts above); "de-duplicated" is what `dedup`
keeps. The de-duplicated error and warning totals are those of
`report/dedup/dedup/<stem>.parquet.tsv`; that report has no reasons, so the
reasons are counted on the profiles `dedup` keeps, rebuilt from the
de-duplication-marked data (the totals match the report in all eight
products). Platforms are in brackets.

**Errors (`mixed` profiles), by reason, cleaned:**

| Product | Errors | `no_variable` | `unknown` | `one_mark` | `several_marks` |
|---|---:|---:|---:|---:|---:|
| Arctic NRT AR | 2,499 (53) | 2,499 | | | |
| Arctic NRT GL | 1,280 (101) | | 175 (30) | 1,105 (77) | 66 (3) |
| Arctic CORA | 4,162 (149) | 4,162 | | | |
| Baltic NRT BO | 2,595 (244) | 2,595 | | | |
| Baltic CORA | 4,359 (329) | 4,359 | | | |
| Mediterranean NRT MO | 1 (1) | | | 1 (1) | |
| Mediterranean NRT GL | 1,223 (59) | | 518 (24) | 702 (41) | 438 (9) |
| Mediterranean CORA | 1,120 (59) | 1,120 | | | |

**Errors, de-duplicated:**

| Product | Errors | `no_variable` | `unknown` | `one_mark` | `several_marks` |
|---|---:|---:|---:|---:|---:|
| Arctic NRT AR | 2,487 (53) | 2,487 | | | |
| Arctic NRT GL | 1,214 (98) | | 141 (30) | 1,073 (74) | 66 (3) |
| Arctic CORA | 4,073 (140) | 4,073 | | | |
| Baltic NRT BO | 2,375 (225) | 2,375 | | | |
| Baltic CORA | 3,890 (306) | 3,890 | | | |
| Mediterranean NRT MO | 1 (1) | | | 1 (1) | |
| Mediterranean NRT GL | 1,119 (57) | | 458 (23) | 658 (40) | 414 (9) |
| Mediterranean CORA | 1,053 (57) | 1,053 | | | |

No `mixed` profile has a fill cell (`fill`: 0 everywhere), and none of the
Arctic NRT GL profiles from the EXUD files is `mixed`, so `no_variable` appears
only in the five products without the variable. The marks behind the codes
(cleaned, de-duplicated in brackets):
- **`one_mark`:**
  - Arctic NRT GL: `D` 1,105 (1,073).
  - Mediterranean NRT GL: `D` 537 (496) and `A` 165 (162).
  - Mediterranean NRT MO: `D` 1 (1).
- **`unknown` alone** (all rows `U`): Arctic NRT GL 109 (75), Mediterranean
  NRT GL 83 (47).
- **`several_marks` errors:** nearly all are `D`+`U`, which also count under
  `unknown`.
  - Arctic NRT GL: 66 (66).
  - Mediterranean NRT GL: 435 (411), plus 3 `A`+`D` (3).

Errors are every mixed profile, so they grow with the new tests. For example,
Arctic NRT AR goes from 768 (the handoff's 0.41 count) to 2,487 de-duplicated.

**Warnings (`down` and `up` profiles), by reason, cleaned:**

| Product | Warnings | `several_marks` | `against_order` | `up_unmarked` |
|---|---:|---:|---:|---:|
| Arctic NRT AR | 0 | | | |
| Arctic NRT GL | 21 (6) | 16 (4) | 5 (2) | |
| Arctic CORA | 497 (7) | | | 497 (7) |
| Baltic NRT BO | 66 (26) | | | 66 (26) |
| Baltic CORA | 167 (47) | | | 167 (47) |
| Mediterranean NRT MO | 97 (3) | | 84 (2) | 13 (1) |
| Mediterranean NRT GL | 6,474 (25) | 188 (9) | 6,296 (18) | 1 (1) |
| Mediterranean CORA | 5,973 (11) | | | 5,973 (11) |

**Warnings, de-duplicated:**

| Product | Warnings | `several_marks` | `against_order` | `up_unmarked` |
|---|---:|---:|---:|---:|
| Arctic NRT AR | 0 | | | |
| Arctic NRT GL | 20 (6) | 16 (4) | 4 (2) | |
| Arctic CORA | 497 (7) | | | 497 (7) |
| Baltic NRT BO | 66 (26) | | | 66 (26) |
| Baltic CORA | 167 (47) | | | 167 (47) |
| Mediterranean NRT MO | 79 (3) | | 66 (2) | 13 (1) |
| Mediterranean NRT GL | 6,220 (25) | 180 (9) | 6,049 (18) | 1 (1) |
| Mediterranean CORA | 5,905 (11) | | | 5,905 (11) |

The warnings break down as follows (cleaned, de-duplicated in brackets):
- **`against_order` in Mediterranean NRT GL:**
  - 6,277 (6,031) `down` profiles marked `A`: 6,274 (6,028) `A` alone, plus 3
    (3) that also carry `D` or `U`;
  - 19 (18) `up` profiles marked `D`: 11 (11) `D`, 8 (7) `A`+`D`.
- **Arctic NRT GL:** 4 (3) `down` profiles marked `A` and 1 (1) `up` profile
  marked `D`.
- **Mediterranean NRT MO:**
  - the 84 (66) `down` profiles marked `A` are HERAKLION and E1M3A;
  - the 13 (13) `up_unmarked` profiles come from `MO_PR_CT_29SO`, which has no
    variable.
- **`several_marks` in Mediterranean NRT GL and Arctic NRT GL:** 177 (170) and
  16 (16) `down` profiles marked `D`+`U` (see below).
- **Mediterranean NRT GL `up_unmarked`:** the 1 profile is marked `U`.

**Against the handoff's 0.41 numbers.** The handoff's numbers come from
nrtqclib's output, which is de-duplicated; against the de-duplicated counts
they all match:
- `up` with no mark: Arctic CORA 497 (7), Baltic CORA 167 (47), Baltic NRT BO
  66 (26), Mediterranean NRT MO 13 (1), Mediterranean CORA 5,905, and the `U`
  profile in Mediterranean NRT GL;
- `up` marked `D` in Mediterranean NRT GL: 11 (4), and marked `A`+`D`: 7;
- Mediterranean NRT MO downcasts marked `A`: 66;
- Mediterranean NRT GL downcasts marked `A`: the handoff's 6,085 are the
  6,028 that stay `down` (warnings) and 57 that the new tests make `mixed`
  (`one_mark` errors).

The local rerun's higher numbers (5,973, 84, 8 and 6,274) were counted before
de-duplication.

### What the downcasts with several marks are

The handoff asked about the 0.41 downcasts with several marks (Arctic NRT GL
82, Mediterranean NRT GL 583+; FNCM, FNOY, FZVN, FGTO, TMFK, IQSU, FNBA and
others). Each one is a single file holding the same cast twice, as two records
with the same time and position:
- one record is marked `D`, with pressures on a grid (0, 910 dbar);
- the other is marked `U`, with pressures up to about 0.03 dbar away
  (4.000001, 910.0002).

After the merge their levels interleave, so the profile has about twice the
levels of one cast but holds only one pass. In 0.42, `dense` finds many of them
(twice the density, irregular steps), so they become `mixed` errors
(`unknown+several_marks`: 66 and 435). The rest stay `down` with a
`several_marks` warning (16 and 177).

The 8 `up` profiles marked `A`+`D` in Mediterranean NRT GL are different: the
two marks cover pressure ranges that don't overlap, as if two records of one
upcast were stored apart.

## Weak points to look at on the site

- **`dense` alone, by platform** (the largest, cleaned data): Arctic NRT AR
  LCLJ 301, 58C7 41, 3YAR 26 (the intended kind); Arctic CORA OW2252 467, LCLJ
  295, SHIP 171, DBFP 64; Arctic NRT GL SHIP 172, OW2252 104, FNBA 54, DBFP 45;
  Mediterranean NRT GL FNCM 131, FNOY 113, FGTO 67, FZVN 65; Mediterranean
  CORA FNCM 105, FNOY 81, FNFP 54, FGTO 52.
- **The cast stored twice.** OW2252, FNCM, FGTO, FNOY and FNFP profiles hold
  every level twice, the copy 0.003 to 0.04 dbar off with equal or rounded
  values (FNCM:2210: 50.000 and 50.003 dbar, both 13.657 °C). `dense` finds
  them (twice the density, irregularity near 0.95). They are two series in one
  profile, as the four `check` profiles are, but not passes of different
  water; a separate name would need a sixth test.
- **SHIP (a catch-all code).** Its median density is 0.2 levels per dbar, so
  a 1 dbar cast with some missing levels (steps of 1, 2 and 4 dbar) reads as
  2 to 3 times denser and irregular (SHIP:35507). These 172 per Arctic GL and
  CORA product are false positives. Ignoring steps longer than twice the
  window's median would clear them (median irregularity 0.34) but brings the
  labelled dense merges down to 0.35 to 0.64, so no threshold keeps all of
  them and drops SHIP; I left the measure as it is for now.
- **`branches` on Baltic NRT** marks 468 profiles that 0.41 left `down`; the
  six single-cast labels it marks are all Baltic NRT or the TOP-1 buoy.

## The "for information" items

- **58S2 (upside down):** not marked by any test (the five `I` rows stay
  `down`). Telling a reversed pressure axis needs the water's structure, not
  the passes: nrtqc-diff's own rule fits better.
- **Broken salinity (OCL0077, TOP-13, ITP-6):** not ctddump's. TOP-1:3, the
  one broken-sensor profile marked, is marked by `branches` because its broken
  values form a second branch.
- **Duplicates under two platform codes (ARH170117:166, EXEC004A:3765):** not
  flagged by `markdup` with the default key: same time, but positions 0.0076°
  apart in longitude (about 470 m), so the 3-decimal key separates them. A
  2-decimal key (`--decimals 2`) would join them, along with more true
  neighbours. Finding the same data under two codes by comparing the values
  would belong in `markdup`; say if you want it.

## How the numbers were made

- **Server run:** ctddump 0.42.0 (the release), the whole chain from
  `convert` (`docs/server_check_0_42.sh`), with the output copied to
  `/scratch/data/aiqc_v2/ctddump/` and the 0.41 cleaned data kept in
  `dedup/markdup_old/`. The counts per product, the files and records by mark,
  the label results and 58GD:5029 come from it:
  - `server_compare.py` compares 0.42 with 0.41 per profile (profiles, rows,
    `is_dup`, marks) and counts the severities and reasons;
  - `server_profiles.py` writes one row per profile: its 0.42 and 0.41 marks,
    the marks on its rows, and whether `dedup` keeps it (the profile with the
    most rows per key, ties by first appearance, `up` keyed apart, as
    `dedup` does);
  - `server_tables.py` prints the tables of this note from those rows, and
    `server_labels.py` compares the labelled profiles with the local rerun.

  The rebuilt `dedup` keeps the same number of errors and warnings as the
  `dedup` reports in all eight products; its profile totals are within 4 of
  them (probably rounding at the key's third decimal).
- **Local reruns** (tuning of the two tests, the merge test, the singles
  sample): each product's 0.41 cleaned data with `cast_pass`, `mixed_by`,
  `is_dup` removed and `src_pass` rebuilt from the 0.41 marks (`mixed` where
  `mixed_by` names `stored`, `up` for `up` profiles), so tests 1 to 3 and the
  up status are those of 0.41; then `ctddump markpass --pass-report`. Under 1 GB
  and at most 4 minutes per product (Arctic CORA). One difference from the
  pipeline: profiles 0.41 marked `mixed` that were upcasts are read as `down`,
  so a few of them gain test names (FMCY:9622); the mixed counts are not
  affected.
- **Scripts and tables:** `docs/missed_merges_check/`:
  - `mkin.py` builds the local input, `runall.sh` runs `markpass`, `score.py`
    compares with 0.41 and the labels;
  - `synthfile.py` and `proto2.py` build the merge test;
  - `syn_final.tsv` and `labels_final.tsv` hold the merge test results and
    the labels with their 0.41 and (local) 0.42 marks;
  - `mkin_direction.py` and `sevtab.sh` made the local severity estimates;
  - `server_*.py` are the server checks above.
