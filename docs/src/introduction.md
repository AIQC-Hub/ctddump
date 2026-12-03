# ctddump

**ctddump** is a small, fast command-line tool for converting oceanographic
**CTD** (Conductivity, Temperature, Depth) data from NetCDF into analysis-ready
formats:

- **Parquet**: the observation data, as a uniform flat table.
- **YAML**: the file metadata (dimensions, variables, global attributes).

It is written in Rust, streams data in bounded memory, and processes whole
directory trees in parallel.

## Data sources

Two families of source files are supported:

| Source | Description |
|--------|-------------|
| **NRT** | Near Real Time: Arctic Sea (`nrt_ar`), Baltic Sea (`nrt_bo`), Mediterranean Sea (`nrt_mo`), Global (`nrt_gl`) |
| **CORA** | Copernicus Ocean Reanalysis: current format (`cora`), legacy format (`cora_legacy`) |
| **Your own** | Any NetCDF laid out like the Copernicus files, described by a mapping file (`generic`); see [Your own NetCDF files](./your-own-netcdf.md) |

## What you can do

| Command | Purpose |
|---------|---------|
| [`convert`](./commands/convert.md) | Convert a single NetCDF file to Parquet. |
| [`batch`](./commands/batch.md) | Convert a whole directory tree to Parquet or YAML, in parallel. |
| [`header`](./commands/header.md) | Extract a single file's metadata to YAML. |
| [`markpres`](./commands/markpres.md) | Check the pressure order of per-file Parquet, and mark the upcasts of full down-and-up casts. |
| [`concat`](./commands/concat.md) | Merge many Parquet (or YAML) files into one. |
| [`report`](./commands/report.md) | Summarise a Parquet or YAML file as a text report. |
| [`filter`](./commands/filter.md) | Filter a Parquet file's profiles by a geographic bounding box. |
| [`dropna`](./commands/dropna.md) | Drop profiles that are entirely NA in any of `temp`/`psal`/`pres`. |
| [`dropqc`](./commands/dropqc.md) | Drop profiles flagged bad in `time_qc` or `position_qc`. |
| [`markpass`](./commands/markpass.md) | Mark every profile `down`, `up` or `mixed` (two or more passes in one profile), keeping the upcasts `markpres` separated (or dropping them, also as `droppres`), and count the casts. |
| [`markdup`](./commands/markdup.md) | Mark duplicate profiles (the same record, date and position, or values) with `is_dup`, `dup_group`, `dup_reason`, `dup_keep` and `dup_drop`. |
| [`dedup`](./commands/dedup.md) | Remove the duplicates `markdup` marked to drop (by date and position, and exact copies). |
| [`compare`](./commands/compare.md) | Report how far each of two Parquet files covers the other's platforms and profiles. |
| [`sqlite`](./commands/sqlite.md) | Export a Parquet file to a SQLite database (platform, profile, observation tables). |
| [`completions`](./completions.md) | Print a shell tab-completion script for bash, zsh, fish, elvish, or powershell. |

## Quick example

```bash
# One file to Parquet
ctddump convert nrt_ar input.nc output.parquet

# A whole Arctic directory, then merge into a single Parquet file
ctddump batch convert nrt_ar --output ./parquet ./netcdf
ctddump concat convert ./parquet arctic.parquet
```

To see what the full pipeline produces, browse the
[live example report site](https://aiqc-hub.github.io/ctddump-report-example/),
built with the [helper scripts](./scripts.md#summary_sitesh).

New here? Start with [Installation](./installation.md), skim the
[Commands](./commands/convert.md), then follow an end-to-end
[regional workflow](./examples/arctic.md).
