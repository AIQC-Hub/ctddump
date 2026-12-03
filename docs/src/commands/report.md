# `report`

Summarise a produced **Parquet** data file or **YAML** header file as a
text report, TSV (default), plain text, or JSON, or assemble a multi-section
**summary page** (`report summary`) from the per-stage TSV reports, or one page
on the full down-and-up casts of several products (`report upcast`).

```
ctddump report parquet [--level global|platform|profile] [--format tsv|text|json] <src.parquet> [dest]
ctddump report yaml    [--format tsv|text|json] <src.yaml> [dest]
ctddump report bad-values <src.parquet> [dest]
ctddump report summary [--report-dir report] [--out-dir output] [--format md|html]
                       [--title TEXT] [--note TEXT]... [-o dest] <stem>
ctddump report upcast  [--report-dir report] [--format md|html] [--title TEXT]
                       [--check TSV] [-o dest] <stem[=label]>...
ctddump report upcast-plots [--report-dir report] [--format md|html] [--title TEXT]
                       [--per-comparison N] [-o dest] <stem=dir[=label]>...
```

The report is written to `dest`, or to **stdout** when `dest` is omitted (so it
pipes cleanly into other tools).

## `report parquet`

Aggregates a data file at one of three levels (`--level`, default `platform`):

| Level | One row per | Identifier columns |
|-------|-------------|--------------------|
| `global` | the whole file | `n_platforms`, `n_profiles` |
| `platform` | `platform_code` | `platform_code`, `n_profiles` |
| `profile` | `(platform_code, profile_no)` | `platform_code`, `profile_no`, `profile_timestamp`, `longitude`, `latitude` |

Every row also reports:

- `n_obs`: number of observations.
- `time_qc_good` / `position_qc_good`: number of **profiles** whose flag is
  `"1"` (CMEMS "good"). These flags are per-profile; at `--level profile` the
  single flag value is shown instead.
- `na_temp` / `na_psal` / `na_pres`: count of missing (null/NaN) values.
- `{temp,psal,pres}_{min,max,mean}`: statistics over the valid (non-NaN)
  values. (Median is intentionally not computed.)
- `{longitude,latitude}_{min,max}`: geographic bounding box over the valid
  positions (`global` and `platform` levels only; at `profile` level the single
  `longitude`/`latitude` is already shown).
- `{temp,psal,pres}_dm_{r,a,d}`: number of observations whose
  [data mode](../output-schema.md#data-mode) is real-time (`R`), adjusted in
  real time (`A`), or delayed mode (`D`), placed after that parameter's
  statistics, followed by `{temp,psal,pres}_dm_unknown`, the observations with
  no data mode (`""`). Each parameter's counts appear only when the file has its
  `<param>_dm` column, so a file converted before the data-mode columns existed
  reports as before.
- `dup_profiles` (`global`/`platform`) or `is_dup` (`profile`): only when the
  file has a [`markdup`](./markdup.md) `is_dup` column.
- `up_profiles` and `mixed_profiles` (`global`/`platform`), or `cast_pass` and
  `mixed_by` (`profile`): only when the file has [`markpass`](./markpass.md)'s
  columns. The other profiles are `down`.
- `error_profiles` and `warning_profiles` (`global`/`platform`), or
  `pass_severity` and `pass_reason` (`profile`): only when the file has
  `markpass`'s severity columns (0.42 on).

```bash
# Per-platform summary
ctddump report parquet --level platform merged.parquet report.tsv

# Whole-file summary, human-readable, to stdout
ctddump report parquet --level global --format text merged.parquet
```

## `report bad-values`

Lists the levels whose source held Sea-Bird's bad value (-9.99e-29) as data,
from `convert`'s `bad_value` column (from 0.43.1; see
[Output schema](../output-schema.md#sea-birds-bad-value)). Meant for a
product's merged Parquet. One TSV row per platform, variable and input flag:

| Column | Meaning |
|--------|---------|
| `platform_code` | the platform |
| `variable` | `temp`, `psal`, `pres` or `deph` |
| `flag` | the variable's input flag (`temp_qc`, ...) on those levels |
| `set_missing` | `true` for temperature and salinity (`convert` set them missing), `false` for pressure and depth (kept, reported only) |
| `levels` | levels |
| `profiles` | profiles (`platform_code`, `profile_no`) |

A file without the column (converted before 0.43.1) gives the header only.
`convert_data.sh` writes it as `report/convert/<stem>.bad_values.tsv`.

```bash
ctddump report bad-values output/convert/nrt_mo_gl.parquet nrt_mo_gl.bad_values.tsv
```

## `report yaml`

Summarises a merged header YAML (as produced by [`concat header`](./concat.md)):
one row per source file.

| Column | Meaning |
|--------|---------|
| `filename` | source file stem |
| `has_temp`, `has_psal`, `has_pres`, `has_deph` | presence of each core measurement variable |
| `has_time_qc`, `has_position_qc` | presence of each profile-level QC flag (`TIME_QC` / `POSITION_QC`) |
| `extra_params` | `;`-joined list of the extra measurement parameters present |

`extra_params` is detected automatically: any `Float` variable dimensioned
`(TIME, DEPTH)` that is not a `_QC` flag and not a core physical
(`TEMP/PSAL/PRES/DEPH`). This captures biogeochemical/biological parameters
(`DOXY`, `FLU2`, `TUR3`, `CPHL`, `NTRA`, …) as well as other non-core
measurements (`CNDC`, `SVEL`, …) without a hard-coded list.

```bash
# YAML header summary as JSON
ctddump report yaml --format json merged.yaml report.json
```

## `report summary`

Assembles a single **Markdown** (default) or **HTML** (`--format html`) page for
one file *stem* (e.g. `nrt_ar_ar`) by reading the TSV reports the pipeline already
produced. It does not scan any Parquet itself, it aggregates the small per-stage
report TSVs, so it is instant.

Given a stem, the source files are **auto-located** at their standard pipeline
paths under `--report-dir` (default `report`) and `--out-dir` (default `output`).
Each section names the files it read on one line, relative to those two
directories:

| Section | Source file(s) |
|---------|----------------|
| File summary | `report/header/<stem>.yaml.tsv` |
| Conversion | `report/convert/<stem>.parquet.tsv` (`<stem>.bad_values.tsv` beside it is not read by the page) |
| Pressure order | `report/convert/checkpres/<stem>.summary.tsv` and `.platforms.tsv` (from `markpres --order-report`) |
| Direction marks | `report/convert/upcast/<stem>.direction.tsv` (from `markpres --upcast-report`) |
| Cleaning → Drop bad QC | `report/clean/dropqc/<stem>.parquet.tsv` |
| Cleaning → Filter by region | `report/clean/filter/<stem>.parquet.tsv` |
| Cleaning → Mark passes | `report/clean/markpass/<stem>.parquet.tsv`; the marks in `<stem>.summary.tsv` and `.platforms.tsv` there (from `markpass --pass-report`); the casts in `<stem>.casts.summary.tsv`, `.casts.profiles.tsv` and `.casts.platforms.tsv` there (from `markpass --report`), with the settings from `report/convert/upcast/<stem>.summary.tsv` (from `markpres --upcast-report`). A tree from 0.38 to 0.40, with `report/clean/droppres/` and its `<stem>.summary.tsv`, `.profiles.tsv` and `.platforms.tsv`, is read too |
| Cleaning → Drop all-NA profiles | `report/clean/dropna/<stem>.parquet.tsv` |
| Deduplication → Mark duplicates | `report/dedup/markdup/<stem>.parquet.tsv` **and** `output/dedup/markdup/<stem>.dups.tsv` |
| Deduplication → Remove duplicates | `report/dedup/dedup/<stem>.parquet.tsv` |
| Comparison | `report/compare/*.tsv` (rows whose `reference` is `<stem>`) |

Any section whose file is absent is **skipped**, so a partially-run pipeline still
produces a valid page (a parent heading appears only when it has at least one
present subsection). The Mark-duplicates section shows its within/across tables
only when the `.dups.tsv` is also present.

Each stage table reports **platforms / profiles / observations**. The
`% of original` and `Deleted` columns compare against the **Conversion** stage
(the baseline "original"); if Conversion is absent, the earliest present stage is
used.

The two **Deduplication** stages ran on the cleaned data, not on the original, so
their tables carry three further columns, `Cleaned`, `% of cleaned` and
`Deleted (cleaned)`, comparing them against the **last cleaning stage present**
(Drop all-NA, else Mark passes, else Filter, else Drop bad QC). When no cleaning stage ran there is
nothing to compare against and the columns are omitted.

When the Conversion report has the `{temp,psal,pres}_dm_{r,a,d}` columns, the
**Conversion** section carries a second table, **Data mode**: one row per
parameter with the number of observations in real-time (`R`), adjusted (`A`),
and delayed mode (`D`), each with its share of all converted observations,
then **Unknown** for those with no data mode. Reports made before the
`_dm_unknown` counts existed have no Unknown columns, so their rows can sum to
less than 100%. Reports of files converted before the data-mode columns existed
have no data-mode columns at all, and the table is omitted.

The **Pressure order** section comes from [`markpres`](./markpres.md), run on
the per-file Parquet before the merge. A first table gives the profiles checked (and
those without any pressure, which are not), those with decreasing pressure (split into reversed and non-monotonic) as shares
of all profiles, and the platforms and files that have any. When there are such
profiles, a **Platforms** table lists the 10 platforms with the most, with their
share of the platform's profiles and the dates of the first and last one. The
full lists stay in the order-report TSVs.

The **Direction marks** section comes from the same `markpres` run: every
source record counted by the direction mark its file gives it (`A`, `D`, `U`,
a fill value, or no variable in the file). A first table gives the records per
mark, and a **Files** table the source files with and without a direction
variable and the records holding a fill value (from
`report/convert/upcast/<stem>.direction_files.tsv`, 0.42 on). When any record has a
mark, a second table sets each mark against the stored order of its
pressures (down, up, flat, no pressure) and counts the marks that disagree:
`A` records stored going down and `D` records stored going up. A **Platforms**
table then lists the 10 platforms with the most such records. The counts are
over whole source files, before the QC and region filters. See
[Reading the direction report](./markpres.md#reading-the-direction-report).

The **Filter by region** section carries a second table, **Bounding box**, with the
minimum and maximum longitude and latitude of the profiles that survived the
filter, in decimal degrees to three places. The extremes are aggregated from the
per-platform `longitude_min` / `longitude_max` / `latitude_min` / `latitude_max`
columns of the stage TSV, so they span every platform in the file. When the
Conversion report is present a second column, `Original`, gives the same extremes
for the converted data before any cleaning ran, which shows how far the filter
tightened the box. Profiles with a missing position are ignored, and if no profile
has a valid position the table is omitted entirely.

The Mark-duplicates section additionally lists the duplicate profiles that `dedup`
would remove, split into:

- **within a platform**: a `dup_group` confined to a single `platform_code`;
- **across platforms**: a group spanning two or more.

(A `dup_group` is a set of profiles that are the same cast, so an
across-platform group is the same cast reported under more than one platform
code.)

A third table, **Duplicate group sizes**, shows how many profiles the groups hold:
one row per distinct size up to 10, then a single `11+` row for the tail. A fourth,
**Duplicates by reason**, counts groups and profiles by `dup_reason` (0.43 and
later).

The **Comparison** section appears when `report/compare/` holds any
[`compare`](./compare.md) TSV whose `reference` column names this stem, i.e. a
comparison run with this product as the reference (the pipeline writes these with
[`compare_data.sh`](../scripts.md)). It gathers every such row across all TSVs in
that directory. A first table, **This product**, gives the reference's own totals
(platforms, profiles, profiles without a matchable key, observations), the
denominators the coverage is measured against; a second, **Coverage of other
products**, has one row per compared product: the common platforms and platform
coverage, the matched profiles and profile coverage, and, among the matched
profiles, how many carry the same versus a different observation count
(`Same obs` / `Diff obs` / `Obs agreement`). All percentages are recomputed from
the counts, so they do not depend on how the compare TSV formatted its own
percentage columns.

### Title and notes

Each section carries a short, generic explanation of what the stage did, the same
prose for every region and dataset. Anything region- or product-specific goes in:

- `--title TEXT`: replaces the default `Summary: <stem>` heading.
- `--note TEXT`: a note rendered under the title; repeat for several notes.

Both are plain text and are escaped in HTML output. In the pipeline these are
supplied per stem by [`summary_data.sh`](../scripts.md), which is the place to edit
what a page says about a given region or product.

```bash
# Markdown page for the Arctic AR stem, to stdout
ctddump report summary nrt_ar_ar

# HTML page, with a title, notes, and non-default roots, to a file
ctddump report summary nrt_bo_bo --report-dir report --out-dir output \
  --format html --title "Baltic Sea: Near Real Time, regional product (BO)" \
  --note "Each source file holds a single platform." \
  -o summary/nrt_bo_bo.html
```

The **Mark passes** stage gives, beside the stage counts, the profiles by mark
(down, up, mixed, and the mixed profiles by test), the 10 platforms with the
most mixed profiles, the settings and counts of the
[upcast check](./markpres.md#full-casts-mark-the-upcast) in the cleaned data
(after the QC and region filters), with whether the upcasts were kept apart or
dropped, a breakdown by case (casts, records, and downcast and upcast levels),
the 10 casts with the largest upcasts (file, records, time, and the downcast's
pressure range, for checking by hand), and the 10 platforms with the most
upcast levels.

## `report upcast`

One page on the full down-and-up casts of several products, from the files
under `<report-dir>/clean/markpass/` (the casts in the cleaned data, and
whether their upcasts were kept apart or dropped; `clean/droppres/` for a tree
from 0.38 to 0.40) and `<report-dir>/convert/upcast/` (`markpres`'s, over whole files). Each
product is given as a stem, optionally
with a label (`nrt_mo_gl="Mediterranean GL"`); a product without reports is left
out, and so is any section whose files are absent.

| Section | Source file(s) |
|---------|----------------|
| By product | `clean/markpass/<stem>.casts.summary.tsv` of each product (or `clean/droppres/<stem>.summary.tsv`), with a total row; the settings from `convert/upcast/<stem>.summary.tsv` |
| Direction marks | `convert/upcast/<stem>.direction.tsv` of each product: records by mark, and the `A` records stored going down and `D` records stored going up, with their shares. No total row: products that share source files (the global NRT files in every region they visit) count those records in each |
| Settings | `convert/upcast/sweep/L<levels>_R<rise>_D<dbar>/<stem>.summary.tsv`: the counts over whole files at the defaults and with one setting changed at a time, written by `convert_data.sh sweep`, with how far the split count moves |
| Casts to check | `convert/upcast/check.tsv` (or `--check TSV`), looked up in each product's `convert/upcast/<stem>.profiles.tsv` |

The casts-to-check file is a TSV with the columns `filename` and `profile_no`,
and optionally `stem` (look in one product only) and `expected` (free text shown
beside the result). Each row gets what `markpres` decided for that record: dropped or
kept as part of a split cast, trimmed as a full cast in one record, kept as an
upcast-only record, or not handled (sorted as before).

```bash
ctddump report upcast nrt_mo_mo="Mediterranean MO" nrt_mo_gl="Mediterranean GL" \
  cora_mo="Mediterranean CORA" -o summary/upcast.md
```

## `report upcast-plots`

A page of the records whose outcome depends on the
[upcast check](./markpres.md#full-casts-mark-the-upcast)'s settings, to confirm
them. It reads the measures of the settings sweep
(`<report-dir>/convert/upcast/sweep/L<levels>_R<rise>_D<dbar>/<stem>.measures.tsv`,
from `convert_data.sh sweep`). For every setting that changes one parameter from
the default, it counts the records whose outcome differs from the default (with
the transitions, such as `sorted to trimmed`), and plots a sample of them,
`--per-comparison` (default 10) per setting, spread over products and platforms,
with shallow Baltic records (no deeper than 20 dbar) first. Each plot is pressure
against level index as stored, read from the product's per-file Parquet, with
the deepest level circled and the dropped levels in red, and its caption names
the file, record, platform, time, position and product.

Each product is given as `STEM=DIR` or `STEM=DIR=LABEL`, where `DIR` holds its
per-file Parquet. The Markdown output carries the plots as inline SVG, so it
renders in the summary site.

```bash
ctddump report upcast-plots -o summary/upcast-plots.md \
  nrt_mo_gl=output/convert/mo/gl="Mediterranean GL" \
  nrt_bo_bo=output/convert/bo/bo="Baltic BO"
```
