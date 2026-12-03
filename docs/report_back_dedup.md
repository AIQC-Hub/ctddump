# Report back from ctddump: what dedup drops, repeated levels, and Sea-Bird's bad value (2026-12-03)

For the nrtqc-diff session. This answers `handoff_ctddump_dedup.md`
("What comes back"). It sits beside `report_back_records.md` (0.43.0).

> **Status: released as 0.43.1; the numbers are final.** They come from the
> server run of 2026-12-03: the whole chain from the NetCDF with 0.43.1
> (`docs/server_check_0_43.sh`, log `check_0_43.log`). For requests 1 to 3
> the server gives the same numbers as the earlier local run. One item is
> still open: the Baltic metadata check (request 3).

## Pin to this release

| | |
|---|---|
| Version | ctddump 0.43.1 |
| Version DOI | 10.5281/zenodo.24790227 |
| Concept DOI | 10.5281/zenodo.24091418 (always the latest version) |
| Replaces | 0.43.0 (10.5281/zenodo.24784591) |

## What changed, and where the rerun starts

All of it is in 0.43.1, as new defaults. No setting is needed.

- `dedup` drops only the obvious duplicates (request 1): by date and position
  as in 0.42, and copies. Everything else is linked and kept.
- A new reason `copy`: two records of one file with the same platform, time,
  position and pressures, and temperature and salinity within 0.01 at every
  level. `record` now means the other records stored again. The 0.01 is
  `--copy-tolerance`; `0` keeps only identical values as copies.
- A new column `dup_drop` says what `dedup` drops. `dup_keep` is the profile
  that stands for its group.
- The copy kept is chosen by structure only (request 2): the most levels, then
  the first in the file. QC flags take no part.
- `markdup` marks repeated levels inside a profile and drops none (`obs_dup`,
  see below). The user asked for this.
- `convert` sets Sea-Bird's bad value missing in temperature and salinity
  (request 5).

**The rerun starts from the NetCDF** (`convert_data.sh all`, then
`clean_data.sh`, `dedup_data.sh`, `compare_data.sh` and `summary_data.sh`),
because `convert` changed. Without request 5 it could have started from
`dedup`.

## Request 1: dropped and kept, per product

Profiles in the `markdup` output (server run). "Removed by 0.43.0" is
0.43.0's local number (`dup_keep` false). "Dropped" is what 0.43.1 drops. "Linked, kept" is
what is still linked after `dedup` (`is_dup` true).

| Product | Profiles | In groups | Removed by 0.43.0 | Dropped by 0.43.1 | Linked, kept | After 0.43.0 | After 0.43.1 |
|---|---:|---:|---:|---:|---:|---:|---:|
| Arctic NRT AR | 306,092 | 17,872 | 11,138 | 10,936 | 297 | 294,954 | 295,156 |
| Arctic NRT GL | 204,763 | 61,308 | 31,761 | 30,444 | 2,605 | 173,002 | 174,319 |
| Arctic CORA | 485,772 | 140,545 | 73,868 | 71,416 | 4,760 | 411,904 | 414,356 |
| Baltic NRT BO | 105,202 | 30,985 | 20,061 | 18,919 | 2,264 | 85,141 | 86,283 |
| Baltic CORA | 191,613 | 83,985 | 47,354 | 32,717 | 29,135 | 144,259 | 158,896 |
| Mediterranean NRT MO | 1,593 | 58 | 33 | 33 | 0 | 1,560 | 1,560 |
| Mediterranean NRT GL | 93,519 | 23,993 | 16,026 | 14,089 | 3,866 | 77,493 | 79,430 |
| Mediterranean CORA | 84,948 | 15,628 | 8,736 | 6,833 | 3,799 | 76,212 | 78,115 |

The groups are the same as in 0.43.0. Only what is dropped changed.

By reason. A profile can have more than one reason, so it can count under
several.

| Product | Dropped: copy | key | record | values | Kept: copy | key | record | values |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| Arctic NRT AR | 1 | 10,936 | 0 | 3 | 1 | 6,643 | 0 | 295 |
| Arctic NRT GL | 1,106 | 29,385 | 4 | 59 | 1,076 | 27,401 | 1,652 | 950 |
| Arctic CORA | 1,483 | 70,004 | 6 | 82 | 1,431 | 63,241 | 2,856 | 1,890 |
| Baltic NRT BO | 0 | 18,919 | 0 | 1 | 0 | 9,836 | 0 | 2,263 |
| Baltic CORA | 742 | 32,028 | 146 | 692 | 708 | 22,638 | 6,984 | 22,117 |
| Mediterranean NRT MO | 0 | 33 | 0 | 0 | 0 | 25 | 0 | 0 |
| Mediterranean NRT GL | 43 | 14,050 | 63 | 89 | 41 | 6,202 | 1,530 | 2,327 |
| Mediterranean CORA | 55 | 6,794 | 52 | 103 | 43 | 5,146 | 1,334 | 2,455 |

A `record` or `values` profile is dropped only when it is also a duplicate by
key or a later copy.

Pairs in `<stem>.pairs.tsv`:

| Product | copy | record | values |
|---|---:|---:|---:|
| Arctic NRT AR | 1 | 0 | 464 |
| Arctic NRT GL | 1,091 | 899 | 527 |
| Arctic CORA | 1,457 | 1,502 | 1,330 |
| Baltic NRT BO | 0 | 0 | 1,162 |
| Baltic CORA | 725 | 3,565 | 11,647 |
| Mediterranean NRT GL | 42 | 811 | 1,208 |
| Mediterranean CORA | 49 | 707 | 1,279 |

About 1,071 of the `copy` pairs are not identical: one record is stored at
lower precision (temperature up to 0.0099 apart, salinity up to 0.0009 apart).
DESI:2744 is one. In 390 `copy` pairs the QC flags differ (98 in Arctic NRT
GL, 140 in Arctic CORA, 144 in Baltic CORA, 5 and 3 in the Mediterranean);
they stay in `pairs.tsv`.

The key duplicates differ a little from 0.42 (for example 29,385 against
29,351 in Arctic NRT GL), because the records of one file now count as one
profile, as 0.42 joined them.

### Named profiles

| Profile | Product | Reason | Result |
|---|---|---|---|
| DBBH:10592 | Med NRT GL | copy | kept (first in the file); 14544 dropped |
| DESI:2744 | Arctic NRT GL | copy | kept (first in the file); 4706 dropped |
| SHIP:383 | Baltic CORA | record | both kept (383 stands for the group) |
| FNCM:2210 | Med NRT GL | record | both kept |
| VRBI2:959 | Arctic NRT GL | record | both kept |
| VRBI2:959 | Arctic CORA | key | dropped; 958 kept (same levels, first in the file) |

OCL0179's coarse and fine records stay profiles of their own, linked by `record`.

### Downstream in ctddump

- `compare` counts each group once: it skips profiles with `dup_keep` false.
  `--all-linked` counts them all. `compare_data.sh` does not pass it.
- In Baltic this lowers the match between NRT and CORA. NRT BO profiles
  matched in Baltic CORA went from 49,661 (57.6%) in 0.42 to 41,048 (48.2%).
  The reason: in a Baltic CORA `values` group the profile that stands for it
  is mostly the EXEC004x code (8,669), and 9,619 station-code profiles (FYN,
  VEJ, ...) are linked with `dup_keep` false. NRT BO uses the station codes,
  so their matches are skipped. The other comparisons changed by less than
  0.2 points.
- The summary page's "Duplicates by reason" table has a "Removed" column.
- Nothing else reads the duplicate columns. nrtqc-diff can leave out linked
  copies with `dup_keep` false.

## Request 2: the copy kept

Done as asked: the most levels, then the first in the file. For a copy that is
the first in the file. For the key duplicates it is 0.42's choice: within a
key, the unit with the most levels, then the first.

## Request 3: how close the value matches are

The `values` pairs by time apart, and how many have fewer than 10 levels (the
smaller of the two):

| Product | Pairs | Across codes | Same minute | Under 1 h | 1 to 24 h | Under 10 levels | Under 10 levels, 1 h or more apart |
|---|---:|---:|---:|---:|---:|---:|---:|
| Arctic NRT AR | 464 | 28 | 12 | 39 | 413 | 36 | 36 |
| Arctic NRT GL | 527 | 85 | 302 | 154 | 71 | 3 | 1 |
| Arctic CORA | 1,330 | 404 | 559 | 210 | 561 | 40 | 34 |
| Baltic NRT BO | 1,162 | 1,157 | 850 | 34 | 278 | 173 | 105 |
| Baltic CORA | 11,647 | 11,002 | 11,075 | 107 | 465 | 724 | 63 |
| Mediterranean NRT GL | 1,208 | 1,085 | 1,172 | 19 | 17 | 40 | 0 |
| Mediterranean CORA | 1,279 | 1,144 | 1,240 | 22 | 17 | 40 | 0 |

- In Baltic CORA, 95% are within the same minute. Most of the pairs 12 h apart
  are noon against midnight on the same date (for example EXEC004F against
  KBH1722 in 1985).
- The short casts a day apart are few: 63 in Baltic CORA, 105 in Baltic NRT.
  Since all `values` pairs are kept, they no longer decide what is dropped.

**Confirmed by anything besides the values?** Not yet. The local Baltic CORA
copy is an older release (updated 2023-09). In 194 of 200 sampled pairs it
holds only one of the two codes, mostly the EXEC004x code. So the station
codes (FYN, VEJ, STO, ROS, VSJ, KBH, SYKE ...) came in as second copies in the
newer release (202511) that the server converts. The server check that
compares every N_PROF variable of both profiles
(`server_check_0_43_baltic.py`) was skipped in this run, as it needed
`ncdump`. It now reads the NetCDF with Python's netCDF4 and runs on its own,
with no ctddump step. This answer is still open until it runs.

## Question 4: FMCY's depth-only years

**The region filter drops them, not the depth conversion.**

- The local copy of `GL_PR_CT_FMCY.nc` (Arctic product) holds 2006 to 2008:
  269, 4,124 and 2,529 profiles.
- All of them get a pressure: 6,895 from depth (`pres_conv` 1), and 27 in 2006
  have PRES of their own.
- Their positions are 34 °W to 1.4 °W and 36 °N to 50 °N: the Atlantic, west
  of the Mediterranean box (5.61 °W to 35.567 °E). FMCY inside the box starts
  in 2014.

The server run confirms it (FMCY by year, every step):

- Mediterranean NRT GL holds FMCY from 2006 to 2013 (269, 4,124, 2,529, 70,
  479, 1 and 4 profiles). Every one has a pressure, from `convert` through
  `dropqc`.
- All of them go at `filter`, the region filter. From 2014 on, FMCY passes it.
- Mediterranean CORA holds FMCY only from 2014.

## Request 5: Sea-Bird's bad value

`convert` now treats exactly -9.99e-29 (as float32 or float64) in temperature
and salinity as missing. The levels stay, with those values missing: no step
of ctddump drops single levels. `dropna` drops a profile left with no
temperature or no salinity at all (likely the one-level EHUU and FKJB
profiles). DYFAMED:34 keeps its 17,738 levels at pressure 0, now missing, and
`obs_dup` marks them as repeated levels. A new level column `bad_value` names the variables that held it
(`temp`, `psal`, `pres`, `deph`, joined by `+`). Pressure and depth keep the
value and are only named there.

The report is `report/convert/<stem>.bad_values.tsv`, from the new command
`ctddump report bad-values`. One row per platform, variable and input flag:
`platform_code`, `variable`, `flag`, `set_missing`, `levels`, `profiles`.

Server run, levels set missing per product (temperature; salinity where it
differs):

| Product | Levels | Profiles |
|---|---:|---:|
| Arctic NRT AR | 108 | 31 (psal 30) |
| Arctic NRT GL | 7,060 | 41 (psal 40) |
| Arctic CORA | 120 | 40 (psal 39) |
| Mediterranean NRT GL | 25,000 | 228 |
| Mediterranean CORA | 24,839 (psal 24,838) | 203 (psal 202) |

Baltic NRT BO, Baltic CORA and Mediterranean NRT MO hold none. A profile is
counted once per input flag, so a profile with two flags counts twice.

Per platform:

| Products | Platform | Levels | Profiles | Input flag (temp / psal) |
|---|---|---:|---:|---|
| Med NRT GL; Med CORA (as 6800418) | DYFAMED | 17,738 | 1 | 3 / 3 |
| Med NRT GL, Arctic NRT GL; Med CORA | FNCM | 6,910 | 11 | 4 / 4 |
| Med NRT GL and CORA | EHUU | 160 | 160 | 4 / 4 |
| Med NRT GL, Arctic NRT GL | FVNM | 117 | 4 | 4 / 4 |
| Arctic NRT AR and CORA | RUB3 | 93 | 20 | **1** / 4 |
| Med NRT GL and CORA | FKJB | 29 | 29 | 4 / 4 |
| Med NRT GL | FHQB | 24 | 5 | 4 / 4 |
| Arctic NRT GL and CORA | CGDT | 15 | 11 | 4 / 4 |
| Med NRT GL, Arctic NRT GL | FNIN | 9 | 6 | 4 / 4 |
| Arctic NRT AR and CORA | 90AQ | 6 | 4 | **1** / 4 |
| Arctic NRT AR and CORA | 58UO | 6 | 4 | **1** (4 levels), 4 (2 levels) / 4 |
| Med NRT GL, Arctic NRT GL | DBBT | 5 (psal 6) | 5 | 4 / 4 |
| Arctic NRT AR | 58GS | 2 | 1 | **1** / 4 |
| Med NRT GL | FNUR | 2 (psal 2) | 1 | 4 / one 3, one 4 |
| Med NRT GL, Arctic NRT GL; Med CORA | FNFP | 1 to 2 | 1 to 2 | 4 / 4 |
| Arctic NRT AR | 58GD | 1 | 1 | 4 / 4 |
| Med NRT GL, Arctic NRT GL | DBBH, FMCY | 1 | 1 | 4 / 4 |
| Med NRT GL; Med CORA | FGA3812 | 1 | 1 | 4 / 4 |
| Med NRT GL | FZVN | 1 | 1 | 4 / 4 |

- The report is taken at `convert`, before the region filter. So the GL
  products list platforms outside their region (FNCM, FVNM in Arctic NRT
  GL), and the numbers are larger than in your table, which came from the
  0.42 output after `filter` and `dedup` (FNCM 5,183 levels in 9 profiles,
  EHUU 156).
- New against your table: 58GD, 58GS, FVNM, FHQB, FNIN, DBBT, FNUR, FNFP,
  DBBH, FMCY, FGA3812, FZVN.
- Flagged good (1) is only temperature, on RUB3, 90AQ, 58UO and 58GS.
  Salinity there is flagged 4.
- **Pressure and depth never hold it**, in any product: the report has no
  `pres` or `deph` rows.
- ctddump checks only the four variables it converts (temperature, salinity,
  pressure, depth). Other variables of the source files are outside its scope.

## What ctddump does not do

ctddump converts the NetCDF to Parquet, drops only obvious duplicates, and
marks what it can see in the data it converts. It does not look for other
problems:

- Placeholders other than Sea-Bird's bad value that the NetCDF does not define
  as fill values (0, 99999 at every level, ...) stay as data. Range checks
  downstream raise them.
- Stations renamed between releases or collections are linked only where the
  `values` rule finds them. Tracking renames beyond that is out of scope.
- Other profile-level problems are for nrtqc-diff.

## Repeated levels inside a profile

The user decided: drop duplicate profiles, but only mark duplicate levels
inside a profile, and let users decide. ctddump never dropped such levels
(`concat` keeps them in source order). Now `markdup` marks them:

- `obs_dup`: `copy` when a level repeats the pressure, temperature and salinity
  of an earlier level of its profile, `pres` when it repeats only the pressure,
  `""` otherwise.
- `obs_dup_of`: the `observation_no` of the first level with that pressure.

`dedup` keeps them all. Server run, after `dedup`:

| Product | Levels | `copy` | `pres` | Profiles | Platforms |
|---|---:|---:|---:|---:|---:|
| Arctic NRT AR | 79,134,005 | 0 | 0 | 0 | 0 |
| Arctic NRT GL | 49,575,677 | 2,234 | 28,538 | 999 | 25 |
| Arctic CORA | 117,087,034 | 7,317 | 34,564 | 1,368 | 34 |
| Baltic NRT BO | 7,735,074 | 586 | 6,635 | 2,699 | 158 |
| Baltic CORA | 15,133,929 | 4,557 | 23,591 | 2,662 | 120 |
| Mediterranean NRT MO | 303,868 | 0 | 2 | 2 | 1 |
| Mediterranean NRT GL | 29,827,202 | 28,799 | 739,991 | 10,127 | 33 |
| Mediterranean CORA | 29,302,647 | 28,413 | 738,376 | 9,500 | 31 |

In the Mediterranean most are FMCY (about 429,000 levels in 1,913
profiles), FGTO (about 174,000) and FNCM.

## The example profiles

The layout and the relation are unchanged: per-file Parquet in
`output/convert/<region>/<product>/<file>.parquet`, matched by
`platform_code` and the file's own `profile_no` (`src_profile_no`). Two
things are new in those files: the `bad_value` column, and temperature and
salinity missing where the source held Sea-Bird's bad value (DYFAMED:34, for
example).
