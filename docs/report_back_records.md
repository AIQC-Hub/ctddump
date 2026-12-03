# Report back from ctddump: records stored again, the merge tests, duplicates under two codes, per-profile facts and the version in the Parquet (2026-12-03)

For the nrtqc-diff session. This answers `handoff_ctddump_records.md`
("What comes back").

> **Status: released as 0.43.0; the numbers are not final.** 0.43.1 follows
> it (see `report_back_dedup.md`). The numbers below come from a **local**
> rerun of 0.43 (`markpass`, `dropna`, `markdup`, `dedup`) on the 0.42 cleaned
> data of all eight products, with `markpres` emulated in Python. The server
> run (`docs/server_check_0_43.sh`) will replace them, and the final numbers
> will be added here. After the local run, the records rule was changed in one
> detail (see Item 1); it affects about 40 profiles of FNBA, FNIN and FNFP in
> the global NRT products.

## Pin to this release

| | |
|---|---|
| Version | ctddump 0.43.0 |
| Version DOI | 10.5281/zenodo.24784591 |
| Concept DOI | 10.5281/zenodo.24091418 (always the latest version) |
| Replaces | 0.42.1 |

**The rerun needs to start no later than the merge**: `convert_data.sh merge`
(markpres and concat on the per-file Parquet of 0.42), then `clean_data.sh`,
`dedup_data.sh`, `compare_data.sh` and `summary_data.sh`. The server rerun goes
from the NetCDF (`convert_data.sh all`), so every file carries the 0.43 metadata
from the first step. Every `profile_no` of 0.42 stays the same. The copies that are now kept apart get new numbers, after all of their
platform's other profiles.

## Item 1: the same cast stored again

### The rule

`markpres` looks at each group of records of one file with the same platform,
time and position (the records `concat` joins into one profile).

- Records join one part only when their pressure ranges do not overlap.
  Touching at one level is allowed; the same range counts as overlapping.
- Records are taken one by one: those with both temperature and salinity
  first, otherwise in stored order. Upcast rows are handled apart from the
  others. A record goes to the first part it does not overlap, else it starts a
  new part.
- Part 0 keeps the profile and its 0.42 number. Each other part becomes a
  profile of its own, numbered after all of its platform's other profiles.
- The new column `src_part` (removed by `markpass`) carries the part.
  `src_profile_no` and `src_observation_no` are kept as before.
- Exception: the group stays joined when no part would hold every variable the
  group has, as with a temperature record and a salinity record of one cast
  (`dropna` would drop both).
- Changed after the local run: a copy with less than the full record (only
  the pressures, or only the temperature) is split off, and the full record
  takes part 0. In the local run, 19 FNBA and FNIN profiles lost their 0.42
  number because a pressure-only copy came first, and 21 FNFP profiles stayed
  joined because one copy has temperature only.
- `markpres --upcast-report` writes `<prefix>.records.tsv`: every record of
  such a group, with its part, pressure range and case (`split` or
  `kept_joined`).

### The duplicates

`markdup` links profiles in three ways, given in the new column `dup_reason`:

- `record`: the copies above (same file, platform, time, position and `up`
  status);
- `key`: the same date and rounded position, as before;
- `values`: the same data under a key of its own (see Item 3).

Linked profiles form one group (`dup_group`). The copy kept (`dup_keep`) has
the most levels, then the fewest levels with a bad flag (`3` or `4` in
`temp_qc`, `psal_qc` or `pres_qc`), then comes first in the file. `dedup`
follows `dup_keep`, and keeps `dup_group`, `dup_reason` and `dup_keep` in its
output.

### Results against `handoff_ctddump_records.tsv` (local)

For each 0.42 profile in the TSV:

- **split**: its records are now two or more profiles;
- **one group**: all of those are in one duplicate group, linked by `record`;
- **kept here**: exactly one of them is kept. Otherwise the group keeps a copy
  from another file, with more levels.

| Product | Relation | Profiles | Split | One group | Kept here | Kept elsewhere | Joined | Mixed 0.42 | Mixed 0.43 |
|---|---|---|---|---|---|---|---|---|---|
| cora_ar | apart | 5 | 0 | 0 | 0 | 0 | 5 | 0 | 0 |
| cora_ar | copy_other_values | 100 | 99 | 99 | 95 | 4 | 1 | 59 | 2 |
| cora_ar | copy_same_values | 1,466 | 1,464 | 1,464 | 1,456 | 8 | 2 | 11 | 1 |
| cora_ar | copy_shifted | 298 | 298 | 298 | 296 | 2 | 0 | 293 | 0 |
| cora_ar | overlapping | 995 | 987 | 987 | 974 | 13 | 8 | 640 | 2 |
| cora_bo | apart | 1 | 0 | 0 | 0 | 0 | 1 | 0 | 0 |
| cora_bo | copy_other_values | 2,694 | 2,694 | 2,694 | 2,672 | 22 | 0 | 244 | 4 |
| cora_bo | copy_same_values | 959 | 959 | 959 | 945 | 14 | 0 | 2 | 0 |
| cora_bo | copy_shifted | 18 | 18 | 18 | 17 | 1 | 0 | 5 | 0 |
| cora_bo | overlapping | 529 | 529 | 529 | 522 | 7 | 0 | 317 | 3 |
| cora_mo | apart | 11 | 0 | 0 | 0 | 0 | 11 | 0 | 0 |
| cora_mo | copy_other_values | 72 | 72 | 72 | 72 | 0 | 0 | 12 | 4 |
| cora_mo | copy_same_values | 58 | 58 | 58 | 56 | 2 | 0 | 8 | 4 |
| cora_mo | copy_shifted | 446 | 446 | 446 | 435 | 11 | 0 | 361 | 1 |
| cora_mo | overlapping | 27 | 27 | 27 | 27 | 0 | 0 | 14 | 9 |
| nrt_ar_ar | copy_same_values | 1 | 1 | 1 | 1 | 0 | 0 | 0 | 0 |
| nrt_ar_gl | apart | 2 | 0 | 0 | 0 | 0 | 2 | 0 | 0 |
| nrt_ar_gl | copy_other_values | 70 | 68 | 68 | 64 | 4 | 2 | 45 | 2 |
| nrt_ar_gl | copy_same_values | 1,098 | 1,097 | 1,097 | 1,089 | 8 | 1 | 8 | 0 |
| nrt_ar_gl | copy_shifted | 164 | 97 | 97 | 96 | 1 | 67 | 160 | 0 |
| nrt_ar_gl | overlapping | 633 | 629 | 629 | 618 | 11 | 4 | 350 | 1 |
| nrt_mo_gl | apart | 7 | 0 | 0 | 0 | 0 | 7 | 0 | 0 |
| nrt_mo_gl | copy_other_values | 71 | 70 | 70 | 70 | 0 | 1 | 12 | 4 |
| nrt_mo_gl | copy_same_values | 51 | 51 | 51 | 50 | 1 | 0 | 9 | 4 |
| nrt_mo_gl | copy_shifted | 571 | 550 | 550 | 536 | 14 | 21 | 404 | 22 |
| nrt_mo_gl | overlapping | 27 | 27 | 27 | 27 | 0 | 0 | 14 | 9 |

- Every `apart` profile stays joined.
- Every `copy_same_values` profile but 3 becomes one profile plus duplicates.
  The 3 kept joined fall under the exception, or are copies the rule change
  splits; the server run will tell.
- Most of the `mixed` marks on copies go away.
- The "Joined" count for `copy_shifted` in nrt_ar_gl (67) and nrt_mo_gl (21)
  is the FNBA, FNIN and FNFP groups that the rule change above splits. The
  server run will show them split.
- The `mixed` that is left on copies is the copy's own: some copies are
  themselves mixed.

### What the `overlapping` profiles are

- Mostly the same cast stored again: pressures shifted 0.2 to 0.3 dbar, or
  stretched about 1% (depth stored as pressure; VRBI2:959, 5 to 1,040 dbar
  against 5 to 1,053 dbar).
- A few are different data: OCL0179 holds a coarse and a fine record; FGTO and
  FKJB hold a `D` and an `A` record; CGDG:1573 is flagged bad throughout.
- The share of levels that overlap is either above 0.9 or below 0.1, nothing
  in between.

All of them are kept apart now: the copies are duplicates, the different data
are profiles of their own.

### Copies whose QC disagrees (local)

`markdup --pairs` writes every pair linked by `record` or `values`. It gives
the levels matched by pressure, and how many have a different `temp_qc`,
`psal_qc` or `pres_qc` flag. `dedup_data.sh` writes it as
`output/dedup/markdup/<stem>.pairs.tsv`.

| Product | Reason | Pairs | QC differs | temp | psal | pres |
|---|---|---|---|---|---|---|
| cora_ar | record | 2,959 | 362 | 195 | 184 | 119 |
| cora_ar | values | 1,330 | 70 | 53 | 44 | 1 |
| cora_bo | record | 4,290 | 647 | 619 | 71 | 9 |
| cora_bo | values | 11,647 | 724 | 127 | 73 | 586 |
| cora_mo | record | 756 | 157 | 111 | 149 | 137 |
| cora_mo | values | 1,279 | 621 | 591 | 578 | 0 |
| nrt_ar_ar | values | 464 | 18 | 17 | 18 | 0 |
| nrt_ar_gl | record | 1,990 | 209 | 92 | 90 | 69 |
| nrt_ar_gl | values | 527 | 50 | 40 | 35 | 1 |
| nrt_bo_bo | values | 1,162 | 15 | 13 | 15 | 13 |
| nrt_mo_gl | record | 853 | 170 | 110 | 161 | 146 |
| nrt_mo_gl | values | 1,208 | 589 | 560 | 549 | 0 |

The platforms with the most: EXEC004F (539) and EXO13346 (304) in Baltic
CORA, GACA in Mediterranean CORA (359) and GL (341), GMZU (152, 145).

## Item 2: what is left of the merge tests

### Changes

- **SHIP in `dense`**: `markpass --dense-skip CODES` (default `SHIP`) leaves
  these codes out of test 5.
  - A per-file baseline does not help: in Arctic NRT GL all 8,953 SHIP
    profiles are in one file, and in Arctic CORA the files are daily (33 of
    1,843 files hold 20 or more SHIP profiles).
  - Result: no SHIP profile is marked by `dense` (171 fewer in Arctic CORA and
    in Arctic NRT GL).
- **`branches` on Baltic NRT**: in a sample of the marks on single casts, most
  were salinity stored at 0.01 in a flat, shallow cast, one or two counts
  flipping on a regular 0.2 dbar grid. The roughness of such branches is 0, so
  they passed.
  - New rule: branches closer than 4 steps of the data's resolution are marked
    only when the pressure steps are irregular too (at least 0.4, measured as
    for `dense`). Merged passes step irregularly.
  - Every labelled `M` and `M?` in the Arctic has an irregularity of 0.43 or
    more; FYN6100014:490 and FYN6100052:196 have 0.05.
  - Options: `--branches-close-steps`, `--branches-close-irregularity`.
  - A plain floor of 4 steps would have removed close merges in 3YAR, LCLJ,
    JWXY and 58C7, so it was not used.
- **`dense` on casts stored twice**: gone with Item 1 (DBFP, TFEA, VRBI2 below).

### The named profiles (local)

| Profile | 0.42 | 0.43 | Note |
|---|---|---|---|
| DBFP:13225 (nrt_ar_gl) | mixed: zigzag | down | split; copy in a `record` group |
| TFEA:2690 (cora_ar) | mixed: zigzag+dense | down | split; copy in a `record` group |
| VRBI2:609 (cora_ar) | mixed: repeat+zigzag | down | split; copy in a `record` group |
| 58GD:5029 (cora_bo) | mixed: stored | mixed: stored | one record with two passes |
| SNGH:187 (cora_bo) | mixed: zigzag | mixed: zigzag | not a copy |
| FYN6100014:490, FYN6100052:196 | mixed: branches | down | close branches, regular steps |
| DMU1001:98, DMU444:100, STR0802008:208 | mixed: branches | mixed: branches | branches 0.10 to 0.16 apart, 10 or more steps: the test sees two passes |
| ARH170117:166, EXEC004A:3765 | mixed: branches | mixed: branches | now one `values` group; EXEC004A:3765 is the copy dropped |

### The merges still missed

None could be found without marking more. Their measures in 0.43 (the new
columns of Item 4):

| Profile | temp sep / ratio | psal sep / ratio | resolution | density ratio | irregularity |
|---|---|---|---|---|---|
| SJY1:344 | 0.161 / 0.062 | 0.147 / 0.065 | 0.009 / 0.001 | 0.78 | 0.49 |
| 3YAR:1049 | 0.006 / 0.0 | 0.051 / 0.20 | 0.01 | 1.21 | 0.68 |
| 58JR:923 | 0.098 / 0.13 | 0.103 / 0.14 | 0.001 | 1.00 | 0.00 |
| CGDT:1231 | 0.054 / 0.12 | 0.031 / 0.13 | 0.0001 / 0.0005 | 1.00 | 0.00 |
| 3YAR:1016 | 0.045 / 0.11 | 0.070 / 0.13 | 0.01 | 1.14 | 0.37 |
| 58JR:7759 | 0.038 / 0.37 | 0.073 / 0.24 | 0.001 | 1.00 | 0.00 |
| 3YAR:493 | 0.010 / 0.0 | 0.017 / 0.0 | 0.01 | 1.39 | 0.53 |
| 58C7:362 | 0.009 / 0.0 | 0.126 / 0.117 | 0.01 | 1.46 | 0.45 |
| JWXY:131 | 0.077 / 0.35 | 0.061 / 0.32 | 0.01 | 1.04 | 0.45 |

- SJY1:344 qualifies on separation and roughness, but fewer than 45% of its
  steps change branch (0.36).
- 3YAR:493's temperature branches are one resolution step apart, the same as
  the Baltic noise.
- 58C7:362 misses on roughness (0.117 against 0.1). Allowing 0.12 marks it,
  but also 281 more profiles in Arctic NRT AR alone (95 3YAR, 44 58C7, 41
  LCLJ), which the labels cannot judge.

So the settings stay, and these are yours to name.

### Counts per test and product (local; 0.42 / 0.43)

| Product | stored | repeat | zigzag | branches | dense | mixed |
|---|---|---|---|---|---|---|
| nrt_ar_ar | 0 / 0 | 0 / 0 | 772 / 772 | 1,791 / 1,782 | 1,257 / 1,232 | 2,499 / 2,473 |
| nrt_ar_gl | 44 / 46 | 99 / 50 | 542 / 273 | 393 / 214 | 621 / 109 | 1,280 / 536 |
| cora_ar | 56 / 58 | 108 / 49 | 1,429 / 1,062 | 2,187 / 1,941 | 2,202 / 1,340 | 4,162 / 2,979 |
| nrt_bo_bo | 1,757 / 1,757 | 82 / 82 | 364 / 364 | 1,018 / 933 | 89 / 83 | 2,595 / 2,521 |
| cora_bo | 2,341 / 2,341 | 386 / 139 | 947 / 797 | 1,067 / 950 | 317 / 106 | 4,359 / 3,701 |
| nrt_mo_mo | 0 / 0 | 0 / 0 | 1 / 1 | 0 / 0 | 0 / 0 | 1 / 1 |
| nrt_mo_gl | 190 / 207 | 238 / 313 | 313 / 307 | 325 / 333 | 672 / 335 | 1,223 / 814 |
| cora_mo | 190 / 206 | 237 / 312 | 292 / 288 | 287 / 296 | 626 / 314 | 1,120 / 735 |

The 0.43 counts include the copies now kept apart. A copy is marked by its
own passes, which is why `stored` and `repeat` rise a little in the
Mediterranean products.

## Item 3: the same data under two platform codes

`markdup` links two profiles by `values` when all of these hold:

- the same number of levels (at least 5) and the same `up` status;
- at most 24 h and 0.1° apart, with different keys;
- level by level in pressure order, temperature and salinity within 0.005
  (both missing is a match), and pressure within 0.1 dbar plus 1% of the
  pressure (depth converted to pressure).

Settings: `--values-*`; `--no-values` turns it off. The copy dropped is chosen
as in Item 1. ARH170117:166 and EXEC004A:3765 are one group; ARH170117:166 is
kept.

Pairs per product (local; "across codes" is pairs under two platform codes):

| Product | Value pairs | Across codes | Profiles in `values` groups |
|---|---|---|---|
| nrt_ar_ar | 464 | 28 | 298 |
| nrt_ar_gl | 527 | 85 | 1,009 |
| cora_ar | 1,330 | 404 | 1,972 |
| nrt_bo_bo | 1,162 | 1,157 | 2,264 |
| cora_bo | 11,647 | 11,002 | 22,809 |
| nrt_mo_mo | 0 | 0 | 0 |
| nrt_mo_gl | 1,208 | 1,085 | 2,416 |
| cora_mo | 1,279 | 1,144 | 2,558 |

- Baltic CORA has by far the most: the EXEC004x collection codes hold the same
  casts as the station codes (EXEC004J with VEJ0006870, EXEC004F with ROS1727,
  EXEC004D with FYN6500053, EXEC004I with STO0801049, ARH170084 with
  EXEC004A).
- Baltic NRT pairs are station code aliases: FYN0018361 with FYN8361, and
  STO0901016 with STR0901016.
- Mediterranean pairs are mostly GACA with IKOD, and ships also stored as SHIP
  (GMZU, EXIC0013).

## Item 4: per-profile facts

`markpass` writes these after `pass_reason`, the same on every row of a
profile; a fact that cannot be measured is null:

| Column | Meaning |
|---|---|
| `temp_resolution`, `psal_resolution` | The resolution the values are stored at, as `branches` estimates it |
| `n_pres` | Distinct pressures |
| `pres_density` | Distinct pressures per dbar of span |
| `pres_density_ratio` | That density against the platform's median (null without a median, and for `SHIP`) |
| `pres_irregularity` | How irregular the pressure steps are (as `dense` measures it) |
| `pres_source` | `PRES`, `DEPH` (converted from depth) or `PRES+DEPH`; null without `pres_conv` |
| `branches_temp_sep`, `branches_temp_ratio`, `branches_temp_switch` | `branches` on temperature: separation, roughness over separation, share of steps changing branch |
| `branches_psal_sep`, `branches_psal_ratio`, `branches_psal_switch` | The same on salinity |

The `branches` measures are null for `up` profiles and short ones.

## Item 5: the version in the Parquet

Every Parquet file a ctddump step writes has these keys in its key-value
metadata:

| Key | Value |
|---|---|
| `ctddump_version` | e.g. `0.43.0` |
| `ctddump_step` | `convert`, `markpres`, `concat`, `filter`, `dropqc`, `markpass`, `droppres`, `dropna`, `markdup` or `dedup` |
| `ctddump_settings` | The step's settings, as JSON |
| `ctddump_history` | The earlier steps, oldest first: a JSON list of `{step, version, settings, files}` |

- Keys written by another tool are kept when all inputs agree on them.
- Before 0.43 no ctddump step wrote any key-value metadata, so `concat` and
  `dedup` dropped nothing.
- A file written before 0.43 shows in the history as an entry with null step,
  version and settings. After a rerun from the merge, the 0.42 per-file
  Parquet appears that way.
- To read: `pl.read_parquet_metadata(path)["ctddump_version"]`.

## Labels file (local)

| Label | Profiles | Mixed 0.42 | Mixed 0.43 |
|---|---|---|---|
| M | 22 | 20 | 20 |
| M? | 10 | 6 | 6 |
| check | 5 | 5 | 2 |
| ok | 12 | 6 | 6 |
| H | 8 | 2 | 0 |
| G | 90 | 1 | 1 |
| N | 36 | 1 | 1 |
| R | 26 | 1 | 1 |
| B, P, U | 13 | 3 | 3 |
| I, S | 12 | 0 | 0 |

- Every `M` that 0.42 marks is still marked.
- No clean `ok` profile is marked.
- Five labels changed: DBFP:13225, TFEA:2690 and VRBI2:609 (Item 1), and
  FYN6100014:490 and FYN6100052:196 (Item 2).

## Per product (local; markdup output)

| Product | Profiles 0.42 | Profiles 0.43 | In groups 0.42 | In groups 0.43 | Groups 0.43 | Dropped by dedup 0.43 | Mixed 0.42 | Mixed 0.43 |
|---|---|---|---|---|---|---|---|---|
| nrt_ar_ar | 306,091 | 306,092 | 17,578 | 17,872 | 6,734 | 11,138 | 2,499 | 2,473 |
| nrt_ar_gl | 202,833 | 204,763 | 56,663 | 61,308 | 29,547 | 31,761 | 1,280 | 536 |
| cora_ar | 482,873 | 485,772 | 133,090 | 140,545 | 66,677 | 73,868 | 4,162 | 2,979 |
| nrt_bo_bo | 105,202 | 105,202 | 28,755 | 30,985 | 10,924 | 20,061 | 2,595 | 2,521 |
| cora_bo | 187,323 | 191,613 | 54,491 | 83,985 | 36,631 | 47,354 | 4,359 | 3,701 |
| nrt_mo_mo | 1,593 | 1,593 | 58 | 58 | 25 | 33 | 1 | 1 |
| nrt_mo_gl | 92,782 | 93,519 | 20,341 | 23,993 | 7,967 | 16,026 | 1,223 | 814 |
| cora_mo | 84,307 | 84,948 | 12,036 | 15,628 | 6,892 | 8,736 | 1,120 | 735 |

The server run adds the cleaned and de-duplicated counts from the full chain.

## How the numbers were made

- **Input:** the 0.42 server output, `dedup/markdup/<stem>.parquet`, rebuilt as
  a `markpass` input. The 0.42 marks were dropped, `src_pass` was rebuilt, and
  the records were split as 0.43's `markpres` does (in Python, with the rule as
  it was before the change noted in Item 1).
- **Run:** the 0.43 release binary ran `markpass`, `dropna`,
  `markdup --pairs` and `dedup` on it.
- **Cost:** at most 285 s and 1.3 GB per step, on Arctic CORA.
- **Tables:** printed by `docs/server_check_0_43.py`, the same script the
  server check uses.
- **Server run** (from the pipeline root, ctddump 0.43 on PATH; it reruns convert, clean, dedup, compare and summary; `-f merge` starts from the merge):

  ```
  bash docs/server_check_0_43.sh -r handoff_ctddump_records.tsv -l handoff_ctddump_review_labels.tsv 2>&1 | tee check_0_43.log
  ```
