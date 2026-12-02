# Baltic Sea

An end-to-end workflow for the Baltic Sea in two phases: **data preparation**
(download, convert, merge, and export the metadata) and **data cleaning** (drop
low-quality profiles and restrict the data to the region).

> This workflow uses the regional **NRT (BO)**, **Global (GL)**, and **CORA**
> products. Copernicus does not yet publish the Global (GL) data for the Baltic,
> so the GL steps currently match no files, `ctddump` reports this and writes
> nothing, and the cleaning / de-duplication steps skip the missing `nrt_bo_gl`
> outputs, activating automatically once GL becomes available. The manual commands
> below therefore cover BO and CORA; the [helper scripts](../scripts.md)
> additionally run the (currently empty) GL steps.

## Data preparation

### Prerequisites

Downloading requires a free [Copernicus Marine](https://marine.copernicus.eu/)
account and the **Copernicus Marine Toolbox**
([documentation](https://help.marine.copernicus.eu/en/collections/9080063-copernicus-marine-toolbox)),
which provides the `copernicusmarine` command used below.

Run everything from a working directory (e.g. `ctddump`). Downloads land under
`source/`; ctddump writes data products under `output/` and summary
reports under `report/` (all created as needed). Create `source`, enter it, and
log in once:

```shell
mkdir source
cd source
copernicusmarine login
```

### 1. Download the data

```shell
# NRT: Baltic (BO)
copernicusmarine get -i cmems_obs-ins_bal_phybgcwav_mynrt_na_irr --dataset-part "history" --filter "*/CT/*"

# CORA: Baltic
copernicusmarine get -i cmems_obs-ins_glo_phy-temp-sal_my_cora_irr --filter "baltic/*/*_PR_CT.nc"

# Back to the working root; the steps below use source/, output/, and report/ relative to it.
cd ..
```

### 2. Convert NetCDF to Parquet

```shell
# NRT BO
ctddump batch convert nrt_bo --threads 10 --output output/convert/bo/bo source

# CORA BO
ctddump batch convert cora --threads 10 --output output/convert/bo/cora source/INSITU_GLO_PHY_TS_DISCRETE_MY_013_001/cmems_obs-ins_glo_phy-temp-sal_my_cora_irr_202511/baltic
```

### 3. Merge the Parquet files

First check the pressure order of the per-file Parquet and mark the upcasts
of full down-and-up casts, since the merge sorts by pressure and hides both
(see [`markpres`](../commands/markpres.md)). The marked copies go to
`output/convert/marked/`; the upcasts are dropped during cleaning:

```shell
# NRT BO
ctddump markpres --threads 10 --order-report report/convert/checkpres/nrt_bo_bo \
  --upcast-report report/convert/upcast/nrt_bo_bo output/convert/bo/bo output/convert/marked/bo/bo

# CORA BO
ctddump markpres --threads 10 --order-report report/convert/checkpres/cora_bo \
  --upcast-report report/convert/upcast/cora_bo output/convert/bo/cora output/convert/marked/bo/cora
```

Then merge the marked copies:

```shell
# NRT BO
ctddump concat convert --threads 10 output/convert/marked/bo/bo output/convert/nrt_bo_bo.parquet

# CORA BO
ctddump concat convert --threads 10 output/convert/marked/bo/cora output/convert/cora_bo.parquet
```

The merge sorts each profile's observations by increasing pressure and drops
observations without a pressure value; add `--no-pres-sort` to keep the source
order (see [Row order and numbering](../output-schema.md#row-order-and-numbering)).

### 4. Export the metadata (headers)

```shell
# NRT BO
ctddump batch header nrt --threads 10 --pattern "BO_PR_CT_*.nc" --output output/header/bo/bo source/INSITU_BAL_PHYBGCWAV_DISCRETE_MYNRT_013_032

# CORA BO
ctddump batch header cora --threads 10 --output output/header/bo/cora source/INSITU_GLO_PHY_TS_DISCRETE_MY_013_001/cmems_obs-ins_glo_phy-temp-sal_my_cora_irr_202511/baltic
```

### 5. Merge the header files

```shell
# NRT BO
ctddump concat header output/header/bo/bo output/header/nrt_bo_bo.yaml

# CORA BO
ctddump concat header output/header/bo/cora output/header/cora_bo.yaml
```

### 6. Summarise the results

Write a platform-level summary of each merged Parquet file and a per-file summary
of each merged header YAML (as TSV).

```shell
mkdir -p report/convert report/header

# NRT BO
ctddump report parquet --level platform output/convert/nrt_bo_bo.parquet report/convert/nrt_bo_bo.parquet.tsv
ctddump report yaml output/header/nrt_bo_bo.yaml report/header/nrt_bo_bo.yaml.tsv

# CORA BO
ctddump report parquet --level platform output/convert/cora_bo.parquet report/convert/cora_bo.parquet.tsv
ctddump report yaml output/header/cora_bo.yaml report/header/cora_bo.yaml.tsv
```

## Data cleaning

Clean the merged Parquet from the preparation phase by dropping low-quality
profiles and restricting the data to the region. Each step reads the previous
step's output, so the stages chain `dropqc → filter → markpass → dropna`.

Create the output directories:

```shell
mkdir -p output/clean/dropqc output/clean/filter output/clean/markpass output/clean/dropna \
         report/clean/dropqc report/clean/filter report/clean/markpass report/clean/dropna
```

### 1. Drop profiles with bad profile-level QC

Drop profiles whose `time_qc` or `position_qc` is a present, non-OK flag;
profiles that are OK (`"1"`) or have missing QC are kept.

```shell
# NRT BO
ctddump dropqc output/convert/nrt_bo_bo.parquet output/clean/dropqc/nrt_bo_bo.parquet

# CORA BO
ctddump dropqc output/convert/cora_bo.parquet output/clean/dropqc/cora_bo.parquet
```

### 2. Filter to the Baltic region

Keep profiles inside the Baltic bounding box (longitude 6 to 30, latitude 53 to
66), then exclude the sub-box (longitude 6 to 15, latitude 60 to 66). The include
step writes an intermediate `.box.parquet` file that the exclude step consumes to
produce the filtered file.

```shell
# NRT BO
ctddump filter --min-lon 6 --max-lon 30 --min-lat 53 --max-lat 66 output/clean/dropqc/nrt_bo_bo.parquet output/clean/filter/nrt_bo_bo.box.parquet
ctddump filter --mode exclude --min-lon 6 --max-lon 15 --min-lat 60 --max-lat 66 output/clean/filter/nrt_bo_bo.box.parquet output/clean/filter/nrt_bo_bo.parquet

# CORA BO
ctddump filter --min-lon 6 --max-lon 30 --min-lat 53 --max-lat 66 output/clean/dropqc/cora_bo.parquet output/clean/filter/cora_bo.box.parquet
ctddump filter --mode exclude --min-lon 6 --max-lon 15 --min-lat 60 --max-lat 66 output/clean/filter/cora_bo.box.parquet output/clean/filter/cora_bo.parquet
```

### 3. Mark the passes

Mark every profile `down`, `up` or `mixed` (the `cast_pass` and `mixed_by`
columns), keeping the upcasts that `markpres` separated before the merge as
profiles of their own, and count the casts in the data that is kept (see
[`markpass`](../commands/markpass.md); `--upcast drop` drops the upcasts
instead).

```shell
# NRT BO
ctddump markpass --pass-report report/clean/markpass/nrt_bo_bo --report report/clean/markpass/nrt_bo_bo.casts output/clean/filter/nrt_bo_bo.parquet output/clean/markpass/nrt_bo_bo.parquet

# CORA BO
ctddump markpass --pass-report report/clean/markpass/cora_bo --report report/clean/markpass/cora_bo.casts output/clean/filter/cora_bo.parquet output/clean/markpass/cora_bo.parquet
```

### 4. Drop profiles with no usable data

Drop profiles that are entirely NA in any of `temp`, `psal`, or `pres`. This runs
after `markpass`, so with `--upcast drop` a profile is judged without its upcast.

```shell
# NRT BO
ctddump dropna output/clean/markpass/nrt_bo_bo.parquet output/clean/dropna/nrt_bo_bo.parquet

# CORA BO
ctddump dropna output/clean/markpass/cora_bo.parquet output/clean/dropna/cora_bo.parquet
```

### 5. Summarise the cleaned data

Summarise each cleaning stage (as TSV), mirroring the data layout under
`report/clean/`.

```shell
# after dropqc
ctddump report parquet --level platform output/clean/dropqc/nrt_bo_bo.parquet report/clean/dropqc/nrt_bo_bo.parquet.tsv
ctddump report parquet --level platform output/clean/dropqc/cora_bo.parquet   report/clean/dropqc/cora_bo.parquet.tsv

# after filter
ctddump report parquet --level platform output/clean/filter/nrt_bo_bo.parquet report/clean/filter/nrt_bo_bo.parquet.tsv
ctddump report parquet --level platform output/clean/filter/cora_bo.parquet   report/clean/filter/cora_bo.parquet.tsv

# after markpass
ctddump report parquet --level platform output/clean/markpass/nrt_bo_bo.parquet report/clean/markpass/nrt_bo_bo.parquet.tsv
ctddump report parquet --level platform output/clean/markpass/cora_bo.parquet report/clean/markpass/cora_bo.parquet.tsv

# after dropna
ctddump report parquet --level platform output/clean/dropna/nrt_bo_bo.parquet report/clean/dropna/nrt_bo_bo.parquet.tsv
ctddump report parquet --level platform output/clean/dropna/cora_bo.parquet   report/clean/dropna/cora_bo.parquet.tsv
```

## Data de-duplication

De-duplicate the cleaned Parquet from the previous phase. Two profiles are
duplicates when they share the same date and position (longitude/latitude rounded
to 3 decimals), ctddump's defaults, across platforms. `markdup` flags them (and
lists them in a TSV); `dedup` removes them, keeping the profile with the most
observations.

Create the output directories:

```shell
mkdir -p output/dedup/markdup output/dedup/dedup report/dedup/markdup report/dedup/dedup
```

### 1. Mark duplicate profiles

```shell
# NRT BO
ctddump markdup output/clean/dropna/nrt_bo_bo.parquet output/dedup/markdup/nrt_bo_bo.parquet output/dedup/markdup/nrt_bo_bo.dups.tsv

# CORA BO
ctddump markdup output/clean/dropna/cora_bo.parquet output/dedup/markdup/cora_bo.parquet output/dedup/markdup/cora_bo.dups.tsv
```

### 2. Summarise the marked data (duplicate counts)

```shell
# NRT BO
ctddump report parquet --level platform output/dedup/markdup/nrt_bo_bo.parquet report/dedup/markdup/nrt_bo_bo.parquet.tsv

# CORA BO
ctddump report parquet --level platform output/dedup/markdup/cora_bo.parquet report/dedup/markdup/cora_bo.parquet.tsv
```

### 3. Remove duplicate profiles

```shell
# NRT BO
ctddump dedup output/dedup/markdup/nrt_bo_bo.parquet output/dedup/dedup/nrt_bo_bo.parquet

# CORA BO
ctddump dedup output/dedup/markdup/cora_bo.parquet output/dedup/dedup/cora_bo.parquet
```

### 4. Summarise the de-duplicated data

```shell
# NRT BO
ctddump report parquet --level platform output/dedup/dedup/nrt_bo_bo.parquet report/dedup/dedup/nrt_bo_bo.parquet.tsv

# CORA BO
ctddump report parquet --level platform output/dedup/dedup/cora_bo.parquet report/dedup/dedup/cora_bo.parquet.tsv
```

> The pipeline is automated by
> [`scripts/download_data.sh`](https://github.com/AIQC-Hub/ctddump/blob/main/scripts/download_data.sh),
> [`scripts/convert_data.sh`](https://github.com/AIQC-Hub/ctddump/blob/main/scripts/convert_data.sh),
> [`scripts/clean_data.sh`](https://github.com/AIQC-Hub/ctddump/blob/main/scripts/clean_data.sh),
> and [`scripts/dedup_data.sh`](https://github.com/AIQC-Hub/ctddump/blob/main/scripts/dedup_data.sh).
> See [Helper scripts](../scripts.md) for their commands and options.
