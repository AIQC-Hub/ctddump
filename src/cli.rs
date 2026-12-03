use clap::{Parser, Subcommand};
use std::path::PathBuf;

use crate::convert::cora_config::{CoraConfig, QcType};
use crate::convert::generic_config::{GenericConfig, Layout};
use crate::convert::nrt_config::NrtConfig;
use crate::dupkey::RoundMode;

#[derive(Parser, Debug)]
#[command(name = "ctddump", version, about = "Convert CTD data from NetCDF to Parquet or YAML")]
pub struct Cli {
    #[command(subcommand)]
    pub command: Commands,
}

#[derive(Subcommand, Debug)]
pub enum Commands {
    /// Convert a single NetCDF file to Parquet
    #[command(name = "convert")]
    Convert {
        #[command(subcommand)]
        format: ConvertFormat,
    },
    /// Batch-process all NetCDF files in a directory tree
    #[command(name = "batch")]
    Batch {
        #[command(subcommand)]
        subcommand: BatchSubcommand,
    },
    /// Extract metadata from a single NetCDF file to YAML
    #[command(name = "header")]
    Header {
        #[command(subcommand)]
        format: HeaderFormat,
    },
    /// Check the pressure order of per-file Parquet and mark which pass each row
    /// belongs to (run before `concat convert`, which keeps the upcasts apart;
    /// `markpass` then marks every profile)
    #[command(name = "markpres")]
    Markpres {
        /// Filename glob used when the source is a directory (default: *.parquet)
        #[arg(long, value_name = "GLOB", default_value = "*.parquet")]
        pattern: String,
        /// Order report: ignore decreases no larger than this, in dbar
        #[arg(long, value_name = "DBAR", default_value_t = 0.0)]
        min_drop: f64,
        /// Order report: use only pressures whose pres_qc is one of these flags
        /// (comma-separated, e.g. 1,2; default: every pressure)
        #[arg(long, value_name = "FLAGS", value_delimiter = ',')]
        pres_qc: Vec<String>,
        /// Number of files processed in parallel (defaults to all CPU cores)
        #[arg(short, long)]
        threads: Option<usize>,
        /// Full down-and-up casts: `drop` finds them and marks their upcasts, which
        /// `concat` keeps as profiles of their own and `markpass --upcast drop`
        /// drops; `keep` finds none (both passes are joined and sorted together,
        /// as in ctddump 0.37.2 and earlier, and only marked; records that
        /// overlap in pressure are still kept apart unless --no-split-records)
        #[arg(long, value_enum, value_name = "MODE", default_value_t = crate::upcast::UpcastMode::Drop)]
        upcast: crate::upcast::UpcastMode,
        /// Fewest levels a pass needs to count as a downcast or an upcast
        #[arg(long, value_name = "N", default_value_t = crate::upcast::DEFAULT_MIN_LEVELS)]
        min_upcast_levels: usize,
        /// Smallest rise of an upcast (and descent of a downcast), as a fraction of
        /// the record's pressure span
        #[arg(long, value_name = "FRACTION", default_value_t = crate::upcast::DEFAULT_MIN_RISE)]
        min_upcast_rise: f64,
        /// Smallest rise of an upcast (and descent of a downcast), in dbar
        #[arg(long, value_name = "DBAR", default_value_t = crate::upcast::DEFAULT_MIN_DBAR)]
        min_upcast_dbar: f64,
        /// Do not split a cast by its records' direction marks (`A` records as the
        /// upcast) where the pressures do not split it
        #[arg(long)]
        no_direction_split: bool,
        /// Join every record of a file with the same platform, time and position,
        /// as ctddump 0.42 and earlier did. By default, records whose pressure
        /// ranges overlap (the same cast stored again) are kept apart, and
        /// `concat` makes each a profile of its own
        #[arg(long)]
        no_split_records: bool,
        /// Write the pressure-order report to <PREFIX>.profiles.tsv, .platforms.tsv
        /// and .summary.tsv
        #[arg(long, value_name = "PREFIX")]
        order_report: Option<PathBuf>,
        /// Write the casts found and the records looked at to <PREFIX>.summary.tsv,
        /// .profiles.tsv, .platforms.tsv and .measures.tsv, every record by
        /// direction mark, stored order and class to .direction.tsv, and the
        /// records with two or more passes in their stored order to .passes.tsv,
        /// and the records kept apart because they overlap to .records.tsv
        #[arg(long, value_name = "PREFIX")]
        upcast_report: Option<PathBuf>,
        /// Source: a directory of Parquet files (as for `concat convert`) or one file
        src: PathBuf,
        /// Where to write the marked copy: a directory (same relative paths), or a
        /// file for a single source file. Omit to write the reports only
        dest: Option<PathBuf>,
    },
    /// Mark every profile `down`, `up` or `mixed` (passes merged into one
    /// profile) in the cast_pass and mixed_by columns, and remove markpres's
    /// columns; with `--upcast drop`, drop the upcasts markpres separated
    #[command(name = "markpass")]
    Markpass {
        /// `keep` keeps the upcasts markpres separated, as `up` profiles; `drop`
        /// drops them, as ctddump 0.38 to 0.40 did
        #[arg(long, value_enum, value_name = "MODE", default_value_t = crate::markpass::UpcastAction::Keep)]
        upcast: crate::markpass::UpcastAction,
        #[command(flatten)]
        tests: MarkpassTests,
        /// Write the casts counted in this file to <PREFIX>.summary.tsv,
        /// .profiles.tsv and .platforms.tsv
        #[arg(long, value_name = "PREFIX")]
        report: Option<PathBuf>,
        /// Write the marks to <PREFIX>.summary.tsv, .platforms.tsv and
        /// .profiles.tsv (the `up` and `mixed` profiles)
        #[arg(long, value_name = "PREFIX")]
        pass_report: Option<PathBuf>,
        /// Source Parquet file (merged from per-file Parquet marked by markpres)
        src: PathBuf,
        /// Output Parquet file
        dest: PathBuf,
    },
    /// The same as `markpass --upcast drop` (ctddump 0.38 to 0.40): drop the
    /// upcasts markpres separated, and mark the profiles
    #[command(name = "droppres")]
    Droppres {
        #[command(flatten)]
        tests: MarkpassTests,
        /// Write the casts counted in this file to <PREFIX>.summary.tsv,
        /// .profiles.tsv and .platforms.tsv
        #[arg(long, value_name = "PREFIX")]
        report: Option<PathBuf>,
        /// Write the marks to <PREFIX>.summary.tsv, .platforms.tsv and
        /// .profiles.tsv (the `up` and `mixed` profiles)
        #[arg(long, value_name = "PREFIX")]
        pass_report: Option<PathBuf>,
        /// Source Parquet file (merged from marked per-file Parquet)
        src: PathBuf,
        /// Output Parquet file
        dest: PathBuf,
    },
    /// Decide the upcasts again at other settings from markpres's measures TSV,
    /// without marking again: writes the same four upcast reports that
    /// `markpres --upcast-report` would write at those settings, in seconds
    #[command(name = "upcast-recount")]
    UpcastRecount {
        /// The <PREFIX>.measures.tsv written by `markpres --upcast-report`
        measures: PathBuf,
        /// Write <PREFIX>.summary.tsv, .profiles.tsv, .platforms.tsv and .measures.tsv
        prefix: PathBuf,
        /// Fewest levels a pass needs to count as a downcast or an upcast
        #[arg(long, value_name = "N", default_value_t = crate::upcast::DEFAULT_MIN_LEVELS)]
        min_upcast_levels: usize,
        /// Smallest rise of an upcast (and descent of a downcast), as a fraction of
        /// the record's pressure span
        #[arg(long, value_name = "FRACTION", default_value_t = crate::upcast::DEFAULT_MIN_RISE)]
        min_upcast_rise: f64,
        /// Smallest rise of an upcast (and descent of a downcast), in dbar
        #[arg(long, value_name = "DBAR", default_value_t = crate::upcast::DEFAULT_MIN_DBAR)]
        min_upcast_dbar: f64,
    },
    /// Concatenate files from a directory tree into a single file
    #[command(name = "concat")]
    Concat {
        #[command(subcommand)]
        subcommand: ConcatSubcommand,
    },
    /// Summarise a Parquet or YAML file as a text report
    #[command(name = "report")]
    Report {
        #[command(subcommand)]
        subcommand: ReportSubcommand,
    },
    /// Filter a Parquet file's profiles by a geographic bounding box
    #[command(name = "filter")]
    Filter {
        /// Keep (include) or drop (exclude) profiles inside the box
        #[arg(long, value_enum, default_value_t = FilterMode::Include)]
        mode: FilterMode,
        /// Western bound: minimum longitude
        #[arg(long, allow_hyphen_values = true)]
        min_lon: f64,
        /// Eastern bound: maximum longitude
        #[arg(long, allow_hyphen_values = true)]
        max_lon: f64,
        /// Southern bound: minimum latitude
        #[arg(long, allow_hyphen_values = true)]
        min_lat: f64,
        /// Northern bound: maximum latitude
        #[arg(long, allow_hyphen_values = true)]
        max_lat: f64,
        /// Source Parquet file
        src: PathBuf,
        /// Output Parquet file
        dest: PathBuf,
    },
    /// Drop profiles that are entirely NA in any of temp/psal/pres
    #[command(name = "dropna")]
    Dropna {
        /// Source Parquet file
        src: PathBuf,
        /// Output Parquet file
        dest: PathBuf,
    },
    /// Drop profiles whose time_qc or position_qc is a present, non-OK flag
    #[command(name = "dropqc")]
    Dropqc {
        /// Source Parquet file
        src: PathBuf,
        /// Output Parquet file
        dest: PathBuf,
    },
    /// Mark duplicate profiles (a copy with the same values, the same record stored again, the same date and position, the same values under another key) with is_dup, dup_group, dup_reason, dup_keep and dup_drop; mark repeated levels inside a profile (obs_dup, obs_dup_of) without dropping them
    #[command(name = "markdup")]
    Markdup {
        /// strftime format applied to profile_timestamp for the key (default: date only)
        #[arg(long, default_value = "%Y-%m-%d")]
        time_format: String,
        /// Decimal places longitude/latitude are rounded to for the key
        #[arg(long, default_value_t = 3)]
        decimals: u32,
        /// How coordinates are rounded for the key
        #[arg(long, value_enum, default_value_t = RoundMode::Round)]
        round_mode: RoundMode,
        #[command(flatten)]
        values: ValuesArgs,
        /// Also write the compared pairs (the same cast stored again, the same
        /// data under another key) with how their QC flags differ to this TSV
        #[arg(long, value_name = "TSV")]
        pairs: Option<PathBuf>,
        /// Source Parquet file
        src: PathBuf,
        /// Output Parquet file (adds is_dup, dup_group, dup_reason, dup_keep and dup_drop)
        dest: PathBuf,
        /// Output TSV listing the duplicated profiles
        dups: PathBuf,
    },
    /// Remove the obvious duplicate profiles: by date and position (as 0.42)
    /// and copies with the same values; profiles linked otherwise stay. Follows markdup's
    /// dup_drop when the file has it
    #[command(name = "dedup")]
    Dedup {
        /// strftime format applied to profile_timestamp for the key (default: date only)
        #[arg(long, default_value = "%Y-%m-%d")]
        time_format: String,
        /// Decimal places longitude/latitude are rounded to for the key
        #[arg(long, default_value_t = 3)]
        decimals: u32,
        /// How coordinates are rounded for the key
        #[arg(long, value_enum, default_value_t = RoundMode::Round)]
        round_mode: RoundMode,
        #[command(flatten)]
        values: ValuesArgs,
        /// Source Parquet file
        src: PathBuf,
        /// Output Parquet file
        dest: PathBuf,
    },
    /// Compare two Parquet files: how far each covers the other's platforms and profiles
    #[command(name = "compare")]
    Compare {
        /// strftime format applied to the time column for the key (default: date only)
        #[arg(long, default_value = "%Y-%m-%d")]
        time_format: String,
        /// Decimal places longitude/latitude are rounded to for the key
        #[arg(long, default_value_t = 3)]
        decimals: u32,
        /// How coordinates are rounded for the key
        #[arg(long, value_enum, default_value_t = RoundMode::Round)]
        round_mode: RoundMode,
        /// Column holding the platform code
        #[arg(long, default_value = "platform_code")]
        platform_col: String,
        /// Column holding the profile time (a datetime, or a float of days since 1950)
        #[arg(long, default_value = "profile_time")]
        time_col: String,
        /// Column holding the longitude
        #[arg(long, default_value = "longitude")]
        lon_col: String,
        /// Column holding the latitude
        #[arg(long, default_value = "latitude")]
        lat_col: String,
        /// Match on time and position only, ignoring the platform code
        #[arg(long)]
        no_platform_key: bool,
        /// Count every profile, also those markdup linked to another that
        /// stands for their group (dup_keep false); by default they are left out
        #[arg(long)]
        all_linked: bool,
        /// Output format
        #[arg(long, value_enum, default_value_t = ReportFormat::Tsv)]
        format: ReportFormat,
        /// First Parquet file
        a: PathBuf,
        /// Second Parquet file (the reference in the first output row)
        b: PathBuf,
        /// Output file (default: stdout)
        dest: Option<PathBuf>,
    },
    /// Export a Parquet file to a SQLite database (platform, profile, observation tables)
    #[command(name = "sqlite")]
    Sqlite {
        /// Source Parquet file
        src: PathBuf,
        /// Output SQLite file (default: the source with a .sqlite extension)
        dest: Option<PathBuf>,
        /// Overwrite the output file if it already exists
        #[arg(long)]
        force: bool,
        /// Add a constant column to a table: TABLE.COLUMN=VALUE (repeatable).
        /// TABLE is platform, profile, or observation; the value type is
        /// inferred as integer, real, or text.
        #[arg(long = "add", value_name = "TABLE.COL=VALUE")]
        add: Vec<String>,
        /// Copy an existing Parquet column into a table: TABLE.COLUMN (repeatable).
        /// For platform/profile the value must be constant within each group.
        #[arg(long = "add-col", value_name = "TABLE.COL")]
        add_col: Vec<String>,
    },
    /// Print a shell completion script to stdout (see the docs for install steps)
    #[command(name = "completions")]
    Completions {
        /// Shell to generate the script for
        #[arg(value_enum)]
        shell: clap_complete::Shell,
    },
}

// ── Report subcommands ────────────────────────────────────────────────────────

/// Aggregation level for a Parquet report.
#[derive(Copy, Clone, Debug, PartialEq, Eq, clap::ValueEnum)]
pub enum ReportLevel {
    /// One summary row for the whole file
    Global,
    /// One row per platform_code
    Platform,
    /// One row per (platform_code, profile_no)
    Profile,
}

/// Output text format for a report.
#[derive(Copy, Clone, Debug, PartialEq, Eq, clap::ValueEnum)]
pub enum ReportFormat {
    /// Tab-separated values (header + rows)
    Tsv,
    /// Human-readable aligned text
    Text,
    /// JSON array of records
    Json,
}

/// Output format for a `report summary` page.
#[derive(Copy, Clone, Debug, PartialEq, Eq, clap::ValueEnum)]
pub enum SummaryFormat {
    /// Markdown page
    Md,
    /// Self-contained HTML page
    Html,
}

#[derive(Subcommand, Debug)]
pub enum ReportSubcommand {
    /// Summarise a Parquet data file
    #[command(name = "parquet")]
    Parquet {
        /// Aggregation level
        #[arg(long, value_enum, default_value_t = ReportLevel::Platform)]
        level: ReportLevel,
        /// Output format
        #[arg(long, value_enum, default_value_t = ReportFormat::Tsv)]
        format: ReportFormat,
        /// Source Parquet file
        src: PathBuf,
        /// Output file (default: stdout)
        dest: Option<PathBuf>,
    },
    /// List the levels whose source held Sea-Bird's bad value (-9.99e-29) as
    /// data, from convert's bad_value column: per platform, variable and input
    /// flag, the levels and profiles (temperature and salinity were set missing,
    /// pressure and depth only reported)
    #[command(name = "bad-values")]
    BadValues {
        /// Source Parquet file (a product's merged Parquet)
        src: PathBuf,
        /// Output TSV (default: stdout)
        dest: Option<PathBuf>,
    },
    /// Summarise a YAML header file
    #[command(name = "yaml")]
    Yaml {
        /// Output format
        #[arg(long, value_enum, default_value_t = ReportFormat::Tsv)]
        format: ReportFormat,
        /// Source YAML file
        src: PathBuf,
        /// Output file (default: stdout)
        dest: Option<PathBuf>,
    },
    /// Assemble a multi-section summary page for one file stem from the pipeline's
    /// TSV reports. Section source files are auto-located under `--report-dir` (and
    /// the markdup duplicates TSV under `--out-dir`); any section whose file is
    /// absent is skipped.
    #[command(name = "summary")]
    Summary {
        /// File stem whose reports to summarise, e.g. `nrt_ar_ar`
        stem: String,
        /// Root of the report/ TSV tree
        #[arg(long, default_value = "report")]
        report_dir: PathBuf,
        /// Root of the output/ data tree (holds the markdup `.dups.tsv`)
        #[arg(long, default_value = "output")]
        out_dir: PathBuf,
        /// Page format
        #[arg(long, value_enum, default_value_t = SummaryFormat::Md)]
        format: SummaryFormat,
        /// Page title (default: `Summary: <stem>`)
        #[arg(long)]
        title: Option<String>,
        /// Note shown under the page title; repeat for several notes
        #[arg(long, value_name = "TEXT")]
        note: Vec<String>,
        /// Output file (default: stdout)
        #[arg(short = 'o', long)]
        output: Option<PathBuf>,
    },
    /// Assemble one Markdown or HTML page on the full down-and-up casts of several
    /// products: the casts droppres dropped from the cleaned data, plus the
    /// settings sweep and a list of casts to check from markpres, when present
    #[command(name = "upcast")]
    Upcast {
        /// Products in page order, as STEM or STEM=LABEL (e.g. nrt_mo_gl="Mediterranean GL")
        #[arg(required = true, value_name = "STEM[=LABEL]")]
        stems: Vec<String>,
        /// Root of the report/ TSV tree (reads <DIR>/clean/droppres/ and
        /// <DIR>/convert/upcast/)
        #[arg(long, default_value = "report")]
        report_dir: PathBuf,
        /// Page format
        #[arg(long, value_enum, default_value_t = SummaryFormat::Md)]
        format: SummaryFormat,
        /// Page title (default: `Full casts`)
        #[arg(long)]
        title: Option<String>,
        /// Casts to check: a TSV with `filename` and `profile_no`, optionally `stem`
        /// and `expected` (default: <report-dir>/convert/upcast/check.tsv, if present)
        #[arg(long, value_name = "TSV")]
        check: Option<PathBuf>,
        /// Output file (default: stdout)
        #[arg(short = 'o', long)]
        output: Option<PathBuf>,
    },
    /// Plot the records whose upcast outcome changes between the default and
    /// another setting of the settings sweep, as a Markdown (inline SVG) or HTML
    /// page
    #[command(name = "upcast-plots")]
    UpcastPlots {
        /// Products in page order, as STEM=PARQUET_DIR or STEM=PARQUET_DIR=LABEL,
        /// where PARQUET_DIR holds the product's per-file Parquet
        #[arg(required = true, value_name = "STEM=DIR[=LABEL]")]
        products: Vec<String>,
        /// Root of the report/ TSV tree (reads <DIR>/convert/upcast/sweep/)
        #[arg(long, default_value = "report")]
        report_dir: PathBuf,
        /// Page format
        #[arg(long, value_enum, default_value_t = SummaryFormat::Md)]
        format: SummaryFormat,
        /// Page title (default: `Full casts: records that change`)
        #[arg(long)]
        title: Option<String>,
        /// Records plotted for each setting compared with the default
        #[arg(long, value_name = "N", default_value_t = 10)]
        per_comparison: usize,
        /// Output file (default: stdout)
        #[arg(short = 'o', long)]
        output: Option<PathBuf>,
    },
}

// ── Filter mode ───────────────────────────────────────────────────────────────

/// Whether profiles inside the box are kept or dropped.
#[derive(Copy, Clone, Debug, PartialEq, Eq, clap::ValueEnum)]
pub enum FilterMode {
    /// Keep only profiles inside the box (drop everything else)
    Include,
    /// Drop profiles inside the box (keep everything else)
    Exclude,
}

// ── Concat subcommands ────────────────────────────────────────────────────────

#[derive(Subcommand, Debug)]
pub enum ConcatSubcommand {
    /// Merge Parquet files into a single Parquet file
    #[command(name = "convert")]
    Convert {
        /// Source directory to search for Parquet files
        src_dir: PathBuf,
        /// Output Parquet file
        output: PathBuf,
        /// Glob pattern to match filenames (default: *.parquet)
        #[arg(long, value_name = "GLOB")]
        pattern: Option<String>,
        /// Do not re-assign profile_no and observation_no after merging
        #[arg(long = "no-renumber")]
        no_renumber: bool,
        /// Sort without `pres`: keep observations in their original per-profile
        /// order instead of reordering by pressure (ignored with --no-renumber)
        #[arg(long = "no-pres-sort")]
        no_pres_sort: bool,
        /// Keep rows with missing (null/NaN) `pres`. By default such rows are
        /// dropped before merging so observation_no stays contiguous
        #[arg(long = "keep-na-pres")]
        keep_na_pres: bool,
        /// Number of threads for parallel renumbering via temporary files in the
        /// output folder (defaults to all CPU cores; use 1 for the sequential,
        /// lowest-memory path; ignored with --no-renumber)
        #[arg(short, long)]
        threads: Option<usize>,
    },
    /// Merge header YAML files into a single YAML file
    #[command(name = "header")]
    Header {
        /// Source directory to search for YAML files
        src_dir: PathBuf,
        /// Output YAML file
        output: PathBuf,
        /// Glob pattern to match filenames (default: *.yaml)
        #[arg(long, value_name = "GLOB")]
        pattern: Option<String>,
    },
}

// ── NRT config overrides ──────────────────────────────────────────────────────

/// Per-field overrides for NRT configuration.
/// Applied on top of `--config` (or the built-in default) in priority order:
/// built-in default < `--config` file < individual flags.
#[derive(clap::Args, Debug, Clone)]
pub struct NrtArgs {
    /// Source contains a DEPH variable
    #[arg(long = "deph-source", overrides_with = "no_deph_source")]
    pub deph_source: bool,
    /// Source has no DEPH variable
    #[arg(long = "no-deph-source", overrides_with = "deph_source")]
    pub no_deph_source: bool,
    /// Derive profile_longitude/profile_latitude from PRECISE_* or DEPLOY_* coords
    #[arg(long = "profile-coords", overrides_with = "no_profile_coords")]
    pub profile_coords: bool,
    /// Do not derive profile coordinate columns
    #[arg(long = "no-profile-coords", overrides_with = "profile_coords")]
    pub no_profile_coords: bool,
    /// Glob pattern matched against filenames for batch file selection (e.g. "AR_PR_CT_*.nc")
    #[arg(long = "pattern", value_name = "GLOB")]
    pub pattern: Option<String>,
}

impl NrtArgs {
    /// Overwrite the fields of `config` for each flag that was explicitly set.
    /// Fields whose flag was not supplied are left unchanged.
    pub fn apply_to(&self, config: &mut NrtConfig) {
        if self.deph_source         { config.has_deph_source = true; }
        else if self.no_deph_source { config.has_deph_source = false; }
        if self.profile_coords         { config.has_profile_coords = true; }
        else if self.no_profile_coords { config.has_profile_coords = false; }
        if let Some(ref p) = self.pattern { config.pattern = Some(p.clone()); }
    }
}

// ── CORA config overrides ─────────────────────────────────────────────────────

/// Per-field overrides for CORA configuration.
/// Applied on top of `--config` (or the built-in default) in priority order:
/// built-in default < `--config` file < individual flags.
#[derive(clap::Args, Debug, Clone)]
pub struct CoraArgs {
    /// Time variable name in the source file (e.g. TIME, JULD)
    #[arg(long = "time-var", value_name = "VAR")]
    pub time_var: Option<String>,
    /// QC flag storage type in the source file
    #[arg(long = "qc-type")]
    pub qc_type: Option<QcType>,
    /// Source has TIME_QC/POSITION_QC variables
    #[arg(long = "time-qc", overrides_with = "no_time_qc")]
    pub time_qc: bool,
    /// Source has no TIME_QC/POSITION_QC variables
    #[arg(long = "no-time-qc", overrides_with = "time_qc")]
    pub no_time_qc: bool,
    /// Source contains a DEPH variable
    #[arg(long = "deph-source", overrides_with = "no_deph_source")]
    pub deph_source: bool,
    /// Source has no DEPH variable
    #[arg(long = "no-deph-source", overrides_with = "deph_source")]
    pub no_deph_source: bool,
    /// Glob pattern matched against filenames for batch file selection (e.g. "CO_*.nc")
    #[arg(long = "pattern", value_name = "GLOB")]
    pub pattern: Option<String>,
}

impl CoraArgs {
    /// Overwrite the fields of `config` for each flag that was explicitly set.
    /// Fields whose flag was not supplied are left unchanged.
    pub fn apply_to(&self, config: &mut CoraConfig) {
        if let Some(ref tv) = self.time_var  { config.time_var  = tv.clone(); }
        if let Some(ref qt) = self.qc_type   { config.qc_type   = qt.clone(); }
        if self.time_qc         { config.has_time_qc = true; }
        else if self.no_time_qc { config.has_time_qc = false; }
        if self.deph_source         { config.has_deph_source = true; }
        else if self.no_deph_source { config.has_deph_source = false; }
        if let Some(ref p) = self.pattern { config.pattern = Some(p.clone()); }
    }
}

// ── generic config overrides ──────────────────────────────────────────────────

/// Per-field overrides for the `generic` mapping file.
/// Applied on top of `--config` (or the built-in default) in priority order:
/// built-in default < `--config` file < individual flags.
#[derive(clap::Args, Debug, Clone)]
pub struct GenericArgs {
    /// Arrangement of profiles and levels in the source
    #[arg(long = "layout")]
    pub layout: Option<Layout>,
    /// Time units, overriding the time variable's `units` attribute
    /// (e.g. "seconds since 1970-01-01")
    #[arg(long = "time-units", value_name = "UNITS")]
    pub time_units: Option<String>,
    /// Platform code used when the source has none
    #[arg(long = "platform-code", value_name = "CODE")]
    pub platform_code: Option<String>,
    /// Glob pattern matched against filenames for batch file selection [default: "*.nc"]
    #[arg(long = "pattern", value_name = "GLOB")]
    pub pattern: Option<String>,
}

impl GenericArgs {
    /// Overwrite the fields of `config` for each flag that was explicitly set.
    pub fn apply_to(&self, config: &mut GenericConfig) {
        if let Some(l) = self.layout { config.layout = l; }
        if let Some(ref u) = self.time_units { config.time_units = Some(u.clone()); }
        if let Some(ref c) = self.platform_code { config.defaults.platform_code = Some(c.clone()); }
        if let Some(ref p) = self.pattern { config.pattern = Some(p.clone()); }
    }
}

// ── convert ──────────────────────────────────────────────────────────────────

#[derive(Subcommand, Debug)]
pub enum ConvertFormat {
    /// NRT Arctic Sea (.nc -> .parquet)
    #[command(name = "nrt_ar")]
    NrtAr {
        #[arg(short, long)] config: Option<PathBuf>,
        #[command(flatten)] nrt_args: NrtArgs,
        src: PathBuf,
        dest: PathBuf,
    },
    /// NRT Baltic Sea (.nc -> .parquet)
    #[command(name = "nrt_bo")]
    NrtBo {
        #[arg(short, long)] config: Option<PathBuf>,
        #[command(flatten)] nrt_args: NrtArgs,
        src: PathBuf,
        dest: PathBuf,
    },
    /// NRT Mediterranean Sea (.nc -> .parquet)
    #[command(name = "nrt_mo")]
    NrtMo {
        #[arg(short, long)] config: Option<PathBuf>,
        #[command(flatten)] nrt_args: NrtArgs,
        src: PathBuf,
        dest: PathBuf,
    },
    /// NRT Global (.nc -> .parquet)
    #[command(name = "nrt_gl")]
    NrtGl {
        #[arg(short, long)] config: Option<PathBuf>,
        #[command(flatten)] nrt_args: NrtArgs,
        src: PathBuf,
        dest: PathBuf,
    },
    /// CORA current format (.nc -> .parquet)
    #[command(name = "cora")]
    Cora {
        #[arg(short, long)] config: Option<PathBuf>,
        #[command(flatten)] cora_args: CoraArgs,
        src: PathBuf,
        dest: PathBuf,
    },
    /// CORA legacy format (.nc -> .parquet)
    #[command(name = "cora_legacy")]
    CoraLegacy {
        #[arg(short, long)] config: Option<PathBuf>,
        #[command(flatten)] cora_args: CoraArgs,
        src: PathBuf,
        dest: PathBuf,
    },
    /// Your own NetCDF, described by a mapping file (.nc -> .parquet)
    #[command(name = "generic")]
    Generic {
        /// Mapping file (TOML) naming the dimensions and variables
        #[arg(short, long)] config: Option<PathBuf>,
        #[command(flatten)] generic_args: GenericArgs,
        src: PathBuf,
        dest: PathBuf,
    },
}

// ── batch ─────────────────────────────────────────────────────────────────────

#[derive(Subcommand, Debug)]
pub enum BatchSubcommand {
    /// Batch-convert .nc → .parquet for all files in a directory tree
    #[command(name = "convert")]
    Convert {
        #[command(subcommand)]
        format: BatchConvertFormat,
    },
    /// Batch-extract .nc → .yaml metadata for all files in a directory tree
    #[command(name = "header")]
    Header {
        #[command(subcommand)]
        format: BatchHeaderFormat,
    },
}

#[derive(Subcommand, Debug)]
pub enum BatchConvertFormat {
    /// NRT Arctic Sea: batch convert .nc → .parquet
    #[command(name = "nrt_ar")]
    NrtAr {
        #[arg(short, long)] config: Option<PathBuf>,
        #[command(flatten)] nrt_args: NrtArgs,
        /// Output directory (flat). Defaults to same directory as each input file.
        #[arg(short, long)] output: Option<PathBuf>,
        /// Number of threads (defaults to all available CPU cores)
        #[arg(short, long)] threads: Option<usize>,
        /// Source directory to search recursively for .nc files
        src_dir: PathBuf,
    },
    /// NRT Baltic Sea: batch convert .nc → .parquet
    #[command(name = "nrt_bo")]
    NrtBo {
        #[arg(short, long)] config: Option<PathBuf>,
        #[command(flatten)] nrt_args: NrtArgs,
        #[arg(short, long)] output: Option<PathBuf>,
        #[arg(short, long)] threads: Option<usize>,
        src_dir: PathBuf,
    },
    /// NRT Mediterranean Sea: batch convert .nc → .parquet
    #[command(name = "nrt_mo")]
    NrtMo {
        #[arg(short, long)] config: Option<PathBuf>,
        #[command(flatten)] nrt_args: NrtArgs,
        #[arg(short, long)] output: Option<PathBuf>,
        #[arg(short, long)] threads: Option<usize>,
        src_dir: PathBuf,
    },
    /// NRT Global: batch convert .nc → .parquet
    #[command(name = "nrt_gl")]
    NrtGl {
        #[arg(short, long)] config: Option<PathBuf>,
        #[command(flatten)] nrt_args: NrtArgs,
        #[arg(short, long)] output: Option<PathBuf>,
        #[arg(short, long)] threads: Option<usize>,
        src_dir: PathBuf,
    },
    /// CORA current format: batch convert .nc → .parquet
    #[command(name = "cora")]
    Cora {
        #[arg(short, long)] config: Option<PathBuf>,
        #[command(flatten)] cora_args: CoraArgs,
        #[arg(short, long)] output: Option<PathBuf>,
        #[arg(short, long)] threads: Option<usize>,
        src_dir: PathBuf,
    },
    /// CORA legacy format: batch convert .nc → .parquet
    #[command(name = "cora_legacy")]
    CoraLegacy {
        #[arg(short, long)] config: Option<PathBuf>,
        #[command(flatten)] cora_args: CoraArgs,
        #[arg(short, long)] output: Option<PathBuf>,
        #[arg(short, long)] threads: Option<usize>,
        src_dir: PathBuf,
    },
    /// Your own NetCDF, described by a mapping file: batch convert .nc → .parquet
    #[command(name = "generic")]
    Generic {
        /// Mapping file (TOML) naming the dimensions and variables
        #[arg(short, long)] config: Option<PathBuf>,
        #[command(flatten)] generic_args: GenericArgs,
        #[arg(short, long)] output: Option<PathBuf>,
        #[arg(short, long)] threads: Option<usize>,
        src_dir: PathBuf,
    },
}

#[derive(Subcommand, Debug)]
pub enum BatchHeaderFormat {
    /// NRT: batch extract .nc → .yaml metadata
    #[command(name = "nrt")]
    Nrt {
        /// Output directory (flat). Defaults to same directory as each input file.
        #[arg(short, long)] output: Option<PathBuf>,
        /// Number of threads (defaults to all available CPU cores)
        #[arg(short, long)] threads: Option<usize>,
        /// Glob pattern matched against filenames [default: "*.nc"]
        #[arg(long = "pattern", value_name = "GLOB")] pattern: Option<String>,
        /// Source directory to search recursively for .nc files
        src_dir: PathBuf,
    },
    /// CORA: batch extract .nc → .yaml metadata
    #[command(name = "cora")]
    Cora {
        #[arg(short, long)] output: Option<PathBuf>,
        #[arg(short, long)] threads: Option<usize>,
        /// Glob pattern matched against filenames [default: "*.nc"]
        #[arg(long = "pattern", value_name = "GLOB")] pattern: Option<String>,
        src_dir: PathBuf,
    },
    /// Any NetCDF (all global attributes): batch extract .nc → .yaml metadata
    #[command(name = "generic")]
    Generic {
        #[arg(short, long)] output: Option<PathBuf>,
        #[arg(short, long)] threads: Option<usize>,
        /// Glob pattern matched against filenames [default: "*.nc"]
        #[arg(long = "pattern", value_name = "GLOB")] pattern: Option<String>,
        src_dir: PathBuf,
    },
}

// ── header ────────────────────────────────────────────────────────────────────

#[derive(Subcommand, Debug)]
pub enum HeaderFormat {
    /// NRT metadata (.nc -> .yaml)
    #[command(name = "nrt")]
    Nrt {
        src: PathBuf,
        dest: PathBuf,
    },
    /// CORA metadata (.nc -> .yaml)
    #[command(name = "cora")]
    Cora {
        src: PathBuf,
        dest: PathBuf,
    },
    /// Any NetCDF, with all global attributes (.nc -> .yaml)
    #[command(name = "generic")]
    Generic {
        src: PathBuf,
        dest: PathBuf,
    },
}

#[cfg(test)]
mod tests {
    use super::{CoraArgs, NrtArgs};
    use crate::convert::cora_config::{CoraConfig, QcType};
    use crate::convert::nrt_config::NrtConfig;

    fn nrt_args(
        deph_source: bool, no_deph_source: bool,
        profile_coords: bool, no_profile_coords: bool,
        pattern: Option<&str>,
    ) -> NrtArgs {
        NrtArgs { deph_source, no_deph_source, profile_coords, no_profile_coords,
                  pattern: pattern.map(str::to_string) }
    }

    fn cora_args(
        time_var: Option<&str>, qc_type: Option<QcType>,
        time_qc: bool, no_time_qc: bool,
        deph_source: bool, no_deph_source: bool,
        pattern: Option<&str>,
    ) -> CoraArgs {
        CoraArgs { time_var: time_var.map(str::to_string), qc_type,
                   time_qc, no_time_qc, deph_source, no_deph_source,
                   pattern: pattern.map(str::to_string) }
    }

    // ── NrtArgs::apply_to ────────────────────────────────────────────────────

    #[test]
    fn test_nrt_no_flags_leaves_config_unchanged() {
        let mut cfg = NrtConfig::nrt_bo(); // deph=true, profile=true
        nrt_args(false, false, false, false, None).apply_to(&mut cfg);
        assert!(cfg.has_deph_source);
        assert!(cfg.has_profile_coords);
        assert!(cfg.pattern.is_none());
    }

    #[test]
    fn test_nrt_deph_source_enables() {
        let mut cfg = NrtConfig::nrt_ar(); // deph=false
        nrt_args(true, false, false, false, None).apply_to(&mut cfg);
        assert!(cfg.has_deph_source);
    }

    #[test]
    fn test_nrt_no_deph_source_disables() {
        let mut cfg = NrtConfig::nrt_bo(); // deph=true
        nrt_args(false, true, false, false, None).apply_to(&mut cfg);
        assert!(!cfg.has_deph_source);
    }

    #[test]
    fn test_nrt_profile_coords_enables() {
        let mut cfg = NrtConfig::nrt_ar(); // profile=false
        nrt_args(false, false, true, false, None).apply_to(&mut cfg);
        assert!(cfg.has_profile_coords);
    }

    #[test]
    fn test_nrt_no_profile_coords_disables() {
        let mut cfg = NrtConfig::nrt_bo(); // profile=true
        nrt_args(false, false, false, true, None).apply_to(&mut cfg);
        assert!(!cfg.has_profile_coords);
    }

    #[test]
    fn test_nrt_pattern_sets_pattern() {
        let mut cfg = NrtConfig::nrt_ar();
        nrt_args(false, false, false, false, Some("MY_*.nc")).apply_to(&mut cfg);
        assert_eq!(cfg.pattern.as_deref(), Some("MY_*.nc"));
    }

    #[test]
    fn test_nrt_none_pattern_does_not_clear_existing() {
        let mut cfg = NrtConfig::nrt_ar();
        cfg.pattern = Some("OLD_*.nc".to_string());
        nrt_args(false, false, false, false, None).apply_to(&mut cfg);
        assert_eq!(cfg.pattern.as_deref(), Some("OLD_*.nc")); // unchanged
    }

    // ── CoraArgs::apply_to ───────────────────────────────────────────────────

    #[test]
    fn test_cora_no_flags_leaves_config_unchanged() {
        let mut cfg = CoraConfig::cora(); // time_var=TIME, qc=Int, time_qc=true, deph=true
        cora_args(None, None, false, false, false, false, None).apply_to(&mut cfg);
        assert_eq!(cfg.time_var, "TIME");
        assert_eq!(cfg.qc_type, QcType::Int);
        assert!(cfg.has_time_qc);
        assert!(cfg.has_deph_source);
    }

    #[test]
    fn test_cora_time_var_override() {
        let mut cfg = CoraConfig::cora(); // time_var=TIME
        cora_args(Some("JULD"), None, false, false, false, false, None).apply_to(&mut cfg);
        assert_eq!(cfg.time_var, "JULD");
    }

    #[test]
    fn test_cora_qc_type_override_to_char() {
        let mut cfg = CoraConfig::cora(); // qc_type=Int
        cora_args(None, Some(QcType::Char), false, false, false, false, None).apply_to(&mut cfg);
        assert_eq!(cfg.qc_type, QcType::Char);
    }

    #[test]
    fn test_cora_no_time_qc_disables() {
        let mut cfg = CoraConfig::cora(); // has_time_qc=true
        cora_args(None, None, false, true, false, false, None).apply_to(&mut cfg);
        assert!(!cfg.has_time_qc);
    }

    #[test]
    fn test_cora_time_qc_enables() {
        let mut cfg = CoraConfig::cora_legacy(); // has_time_qc=false
        cora_args(None, None, true, false, false, false, None).apply_to(&mut cfg);
        assert!(cfg.has_time_qc);
    }

    #[test]
    fn test_cora_deph_source_enables() {
        let mut cfg = CoraConfig::cora_legacy(); // has_deph_source=false
        cora_args(None, None, false, false, true, false, None).apply_to(&mut cfg);
        assert!(cfg.has_deph_source);
    }

    #[test]
    fn test_cora_no_deph_source_disables() {
        let mut cfg = CoraConfig::cora(); // has_deph_source=true
        cora_args(None, None, false, false, false, true, None).apply_to(&mut cfg);
        assert!(!cfg.has_deph_source);
    }

    #[test]
    fn test_cora_pattern_sets_pattern() {
        let mut cfg = CoraConfig::cora();
        cora_args(None, None, false, false, false, false, Some("CO_*.nc")).apply_to(&mut cfg);
        assert_eq!(cfg.pattern.as_deref(), Some("CO_*.nc"));
    }
}

/// The settings of tests 2 and 3 of `markpass` (test 1 is markpres's).
#[derive(clap::Args, Debug, Clone, PartialEq)]
pub struct MarkpassTests {
    /// Repeated pressures: smallest share of the levels (with a temperature)
    /// that repeat a pressure with a different temperature
    #[arg(long, value_name = "FRACTION", default_value_t = crate::passes::DEFAULT_REPEAT_MIN_SHARE)]
    pub repeat_min_share: f64,
    /// Repeated pressures: fewest such levels
    #[arg(long, value_name = "N", default_value_t = crate::passes::DEFAULT_REPEAT_MIN_LEVELS)]
    pub repeat_min_levels: usize,
    /// Repeated pressures: smallest temperature difference, in degrees C
    #[arg(long, value_name = "DEGC", default_value_t = crate::passes::DEFAULT_REPEAT_MIN_DIFF)]
    pub repeat_min_diff: f64,
    /// Repeated pressures: run the test on `up` profiles too (one upcast is one
    /// stored pass, and densely sampled climbs share pressures)
    #[arg(long)]
    pub repeat_up: bool,
    /// Interleaved passes: smallest offset of a level from its neighbours (a),
    /// for temperature and salinity alike
    #[arg(long, value_name = "VALUE", default_value_t = crate::passes::DEFAULT_ZIGZAG_MIN_OFFSET)]
    pub zigzag_min_offset: f64,
    /// Interleaved passes: fewest levels in a run (m)
    #[arg(long, value_name = "N", default_value_t = crate::passes::DEFAULT_ZIGZAG_MIN_RUN)]
    pub zigzag_min_run: usize,
    /// Interleaved passes: largest smoothness of a run (c)
    #[arg(long, value_name = "RATIO", default_value_t = crate::passes::DEFAULT_ZIGZAG_MAX_SMOOTHNESS)]
    pub zigzag_max_smoothness: f64,
    /// Two branches: levels in the running window (a line in pressure and the
    /// midpoint of the offsets from it) that splits the upper and lower branch
    #[arg(long, value_name = "N", default_value_t = crate::passes::DEFAULT_BRANCHES_TREND_LEVELS)]
    pub branches_trend_levels: usize,
    /// Two branches: levels in a window the branches are measured over
    #[arg(long, value_name = "N", default_value_t = crate::passes::DEFAULT_BRANCHES_WINDOW)]
    pub branches_window: usize,
    /// Two branches: levels between the starts of two windows
    #[arg(long, value_name = "N", default_value_t = crate::passes::DEFAULT_BRANCHES_STEP)]
    pub branches_step: usize,
    /// Two branches: fewest levels (with a value) for the test to run
    #[arg(long, value_name = "N", default_value_t = crate::passes::DEFAULT_BRANCHES_MIN_LEVELS)]
    pub branches_min_levels: usize,
    /// Two branches: smallest separation of the branches (at least twice the
    /// data's resolution), for temperature and salinity alike
    #[arg(long, value_name = "VALUE", default_value_t = crate::passes::DEFAULT_BRANCHES_MIN_SEP)]
    pub branches_min_sep: f64,
    /// Two branches: branches closer than this many steps of the data's
    /// resolution are close, and need irregular pressure steps
    #[arg(long, value_name = "N", default_value_t = crate::passes::DEFAULT_BRANCHES_CLOSE_STEPS)]
    pub branches_close_steps: f64,
    /// Two branches: smallest irregularity of the pressure steps for close
    /// branches (as --dense-min-irregularity)
    #[arg(long, value_name = "CV", default_value_t = crate::passes::DEFAULT_BRANCHES_CLOSE_IRREGULARITY)]
    pub branches_close_irregularity: f64,
    /// Two branches: largest roughness of the branches over their separation
    #[arg(long, value_name = "RATIO", default_value_t = crate::passes::DEFAULT_BRANCHES_MAX_RATIO)]
    pub branches_max_ratio: f64,
    /// Two branches: smallest share of steps that change branch
    #[arg(long, value_name = "FRACTION", default_value_t = crate::passes::DEFAULT_BRANCHES_MIN_SWITCH)]
    pub branches_min_switch: f64,
    /// Dense passes: smallest density (distinct pressures per dbar) over the
    /// platform's median
    #[arg(long, value_name = "RATIO", default_value_t = crate::passes::DEFAULT_DENSE_MIN_RATIO)]
    pub dense_min_ratio: f64,
    /// Dense passes: smallest irregularity of the pressure steps (median
    /// coefficient of variation over windows of 20 steps)
    #[arg(long, value_name = "CV", default_value_t = crate::passes::DEFAULT_DENSE_MIN_IRREGULARITY)]
    pub dense_min_irregularity: f64,
    /// Dense passes: fewest distinct pressures for a profile to be tested
    #[arg(long, value_name = "N", default_value_t = crate::passes::DEFAULT_DENSE_MIN_LEVELS)]
    pub dense_min_levels: usize,
    /// Dense passes: fewest down profiles of a platform in its median density
    /// (the test is skipped on platforms with fewer)
    #[arg(long, value_name = "N", default_value_t = crate::passes::DEFAULT_DENSE_MIN_PROFILES)]
    pub dense_min_profiles: usize,
    /// Dense passes: platform codes to skip, comma separated (catch-all codes
    /// whose profiles come from many platforms; '' skips none)
    #[arg(long, value_name = "CODES", value_delimiter = ',', default_value = "SHIP")]
    pub dense_skip: Vec<String>,
}

impl MarkpassTests {
    pub fn repeat(&self) -> crate::passes::RepeatConfig {
        crate::passes::RepeatConfig {
            min_share: self.repeat_min_share,
            min_levels: self.repeat_min_levels,
            min_diff: self.repeat_min_diff,
            up: self.repeat_up,
        }
    }

    pub fn branches(&self) -> crate::passes::BranchConfig {
        crate::passes::BranchConfig {
            trend_levels: self.branches_trend_levels,
            window: self.branches_window,
            step: self.branches_step,
            min_levels: self.branches_min_levels,
            min_sep: self.branches_min_sep,
            close_steps: self.branches_close_steps,
            close_irregularity: self.branches_close_irregularity,
            max_ratio: self.branches_max_ratio,
            min_switch: self.branches_min_switch,
        }
    }

    pub fn dense(&self) -> crate::passes::DenseConfig {
        crate::passes::DenseConfig {
            min_ratio: self.dense_min_ratio,
            min_irregularity: self.dense_min_irregularity,
            min_levels: self.dense_min_levels,
            min_profiles: self.dense_min_profiles,
        }
    }

    pub fn zigzag(&self) -> crate::passes::ZigzagConfig {
        crate::passes::ZigzagConfig {
            min_offset: self.zigzag_min_offset,
            min_run: self.zigzag_min_run,
            max_smoothness: self.zigzag_max_smoothness,
        }
    }
}

/// How `markdup` and `dedup` find the same data under keys of their own.
#[derive(clap::Args, Debug, Clone)]
pub struct ValuesArgs {
    /// Do not look for the same data under another key (another platform code,
    /// a position or time just apart)
    #[arg(long)]
    pub no_values: bool,
    /// Same data: largest time difference, in hours
    #[arg(long, value_name = "HOURS", default_value_t = 24.0)]
    pub values_max_hours: f64,
    /// Same data: largest difference in longitude and in latitude, in degrees
    #[arg(long, value_name = "DEG", default_value_t = 0.1)]
    pub values_max_deg: f64,
    /// Same data: fewest levels a profile needs
    #[arg(long, value_name = "N", default_value_t = 5)]
    pub values_min_levels: usize,
    /// Same data: largest difference in temperature and in salinity at any level
    #[arg(long, value_name = "VALUE", default_value_t = 0.005)]
    pub values_tolerance: f64,
    /// Same data: largest pressure difference at any level, in dbar, on top of
    /// --values-pres-share of the pressure
    #[arg(long, value_name = "DBAR", default_value_t = 0.1)]
    pub values_pres_tolerance: f64,
    /// Same data: share of the pressure allowed on top of
    /// --values-pres-tolerance (pressures converted from depth)
    #[arg(long, value_name = "FRACTION", default_value_t = 0.01)]
    pub values_pres_share: f64,
    /// Copy (`copy`, dropped by dedup): records of one file with the same
    /// pressures whose temperature and salinity differ by at most this at every
    /// level (a copy stored at lower precision); 0 for identical values only
    #[arg(long, value_name = "VALUE", default_value_t = 0.01)]
    pub copy_tolerance: f64,
}

impl ValuesArgs {
    pub fn opts(&self) -> crate::dupgroups::ValuesOpts {
        crate::dupgroups::ValuesOpts {
            enabled: !self.no_values,
            max_hours: self.values_max_hours,
            max_deg: self.values_max_deg,
            min_levels: self.values_min_levels,
            tolerance: self.values_tolerance,
            pres_tolerance: self.values_pres_tolerance,
            pres_share: self.values_pres_share,
            copy_tolerance: self.copy_tolerance,
        }
    }
}
