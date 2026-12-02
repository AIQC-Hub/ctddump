//! `report summary`: assemble a multi-section Markdown or HTML page for one file
//! stem from the TSV reports produced by the pipeline.
//!
//! Every section's source file is auto-located under the standard pipeline layout
//! (`report/…` for the summary TSVs, `output/…` for the markdup duplicates TSV).
//! A section is emitted only when its file(s) exist, so a partially-run pipeline
//! still produces a valid page with just the available sections.
//!
//! The per-stage counts (platforms / profiles / observations) come from the
//! `report parquet --level platform` TSVs; the "% of original" / "Deleted" columns
//! compare each stage against the Conversion stage (or, if that is absent, the
//! earliest stage present). The Deduplication stages are additionally compared
//! against the *cleaned* counts — the last cleaning stage present — since that is
//! the input they actually ran on. The Mark-duplicates section reads the
//! `.dups.tsv` and splits duplicates into within-platform (a `dup_group` confined
//! to one platform) and across-platform (a group spanning two or more), and
//! tabulates how many profiles the duplicate groups hold.
//!
//! The Pressure-order section reads the `checkpres` summary and platforms TSVs
//! (the source order of the per-file data, before the merge sorted it). The
//! "Mark passes" cleaning stage reads the cast reports that `markpass --report`
//! writes (`<stem>.casts.*.tsv`: the down-and-up casts whose upcast markpres
//! separated, kept as profiles of their own or dropped), with the settings from
//! the summary that `markpres --upcast-report` writes, and the marks that
//! `markpass --pass-report` writes (`<stem>.summary.tsv`, `.platforms.tsv`:
//! profiles `down`, `up` or `mixed`). A report tree from 0.38 to 0.40, with
//! `clean/droppres/` instead of `clean/markpass/`, is read too.
//!
//! The Direction marks section reads the `direction.tsv` that
//! `markpres --upcast-report` writes: every source record counted by its
//! `DIRECTION` mark against the order of its stored pressures.
//!
//! The page title and any notes are supplied by the caller (the pipeline scripts
//! pass a human-readable title and region- or product-specific notes); the section
//! prose is generic and applies to every region and dataset.

use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::collections::HashMap;
use std::collections::HashSet;
use std::error::Error;
use std::fs::File;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use crate::cli::SummaryFormat;

/// Distinct duplicate-group sizes are listed up to this many profiles per group;
/// larger groups collapse into one `<cap+1>+` row so the table stays bounded.
const GROUP_SIZE_CAP: u64 = 10;

/// Everything `run` needs besides the stem.
pub struct Opts<'a> {
    pub report_dir: &'a Path,
    pub out_dir: &'a Path,
    pub format: SummaryFormat,
    /// Page title; defaults to `Summary: <stem>`.
    pub title: Option<&'a str>,
    /// Free-text notes rendered under the page title.
    pub notes: &'a [String],
    pub output: Option<&'a Path>,
}

/// Assemble the summary page for `stem` and write it to `o.output` (or stdout).
pub fn run(stem: &str, o: Opts) -> Result<(), Box<dyn Error>> {
    let paths = StemPaths::new(stem, o.report_dir, o.out_dir);
    let sections = build_sections(&paths, stem)?;
    let title = o.title.map_or_else(|| format!("Summary: {stem}"), str::to_string);

    let page = match o.format {
        SummaryFormat::Md => render_md(&title, o.notes, &sections),
        SummaryFormat::Html => render_html(&title, o.notes, &sections),
    };

    let mut w: Box<dyn Write> = match o.output {
        Some(p) => Box::new(
            File::create(p).map_err(|e| format!("Cannot create {}: {}", p.display(), e))?,
        ),
        None => Box::new(io::stdout().lock()),
    };
    w.write_all(page.as_bytes())?;
    w.flush()?;
    Ok(())
}

// ── Auto-located source files ─────────────────────────────────────────────────

/// The TSV files a summary can draw on, at their standard pipeline paths.
struct StemPaths {
    yaml: PathBuf,        // report/header/<stem>.yaml.tsv
    convert: PathBuf,     // report/convert/<stem>.parquet.tsv
    checkpres: PathBuf,   // report/convert/checkpres/<stem>.summary.tsv
    checkpres_platforms: PathBuf, // report/convert/checkpres/<stem>.platforms.tsv
    upcast_settings: PathBuf, // report/convert/upcast/<stem>.summary.tsv (markpres)
    direction: PathBuf,   // report/convert/upcast/<stem>.direction.tsv (markpres)
    direction_files: PathBuf, // report/convert/upcast/<stem>.direction_files.tsv (markpres, 0.42 on)
    upcast: PathBuf,      // report/clean/markpass/<stem>.casts.summary.tsv
    upcast_platforms: PathBuf, // report/clean/markpass/<stem>.casts.platforms.tsv
    upcast_profiles: PathBuf, // report/clean/markpass/<stem>.casts.profiles.tsv
    passes: PathBuf,      // report/clean/markpass/<stem>.summary.tsv
    passes_platforms: PathBuf, // report/clean/markpass/<stem>.platforms.tsv
    dropqc: PathBuf,      // report/clean/dropqc/<stem>.parquet.tsv
    droppres: PathBuf,    // report/clean/markpass/<stem>.parquet.tsv
    dropna: PathBuf,      // report/clean/dropna/<stem>.parquet.tsv
    filter: PathBuf,      // report/clean/filter/<stem>.parquet.tsv
    markdup: PathBuf,     // report/dedup/markdup/<stem>.parquet.tsv
    dups: PathBuf,        // output/dedup/markdup/<stem>.dups.tsv
    dedup: PathBuf,       // report/dedup/dedup/<stem>.parquet.tsv
    compare_dir: PathBuf, // report/compare/  (scanned for rows referencing this stem)
}

impl StemPaths {
    fn new(stem: &str, report_dir: &Path, out_dir: &Path) -> Self {
        let pq = |sub: &str| report_dir.join(sub).join(format!("{stem}.parquet.tsv"));
        // The markpass stage (0.41 on), or droppres's (0.38 to 0.40), whose cast
        // reports had no `.casts` infix.
        let new = report_dir.join("clean/markpass");
        let old = report_dir.join("clean/droppres");
        let (stage, casts) = if !new.exists() && old.exists() { (old, "") } else { (new, "casts.") };
        StemPaths {
            yaml: report_dir.join("header").join(format!("{stem}.yaml.tsv")),
            convert: pq("convert"),
            checkpres: report_dir.join("convert/checkpres").join(format!("{stem}.summary.tsv")),
            checkpres_platforms: report_dir.join("convert/checkpres").join(format!("{stem}.platforms.tsv")),
            upcast_settings: report_dir.join("convert/upcast").join(format!("{stem}.summary.tsv")),
            direction: report_dir.join("convert/upcast").join(format!("{stem}.direction.tsv")),
            direction_files: report_dir.join("convert/upcast").join(format!("{stem}.direction_files.tsv")),
            upcast: stage.join(format!("{stem}.{casts}summary.tsv")),
            upcast_platforms: stage.join(format!("{stem}.{casts}platforms.tsv")),
            upcast_profiles: stage.join(format!("{stem}.{casts}profiles.tsv")),
            passes: report_dir.join("clean/markpass").join(format!("{stem}.summary.tsv")),
            passes_platforms: report_dir.join("clean/markpass").join(format!("{stem}.platforms.tsv")),
            dropqc: pq("clean/dropqc"),
            droppres: stage.join(format!("{stem}.parquet.tsv")),
            dropna: pq("clean/dropna"),
            filter: pq("clean/filter"),
            markdup: pq("dedup/markdup"),
            dups: out_dir.join("dedup/markdup").join(format!("{stem}.dups.tsv")),
            dedup: pq("dedup/dedup"),
            compare_dir: report_dir.join("compare"),
        }
    }
}

// ── Minimal TSV reader ─────────────────────────────────────────────────────────

/// A parsed tab-separated file: a header plus string rows. The report TSVs are
/// small (one row per platform / per source file), so a plain std parse is enough
/// and avoids depending on a Polars CSV reader feature.
pub(super) struct Tsv {
    pub(super) header: Vec<String>,
    pub(super) rows: Vec<Vec<String>>,
}

impl Tsv {
    pub(super) fn read(path: &Path) -> Result<Tsv, Box<dyn Error>> {
        let content = std::fs::read_to_string(path)
            .map_err(|e| format!("Cannot read {}: {}", path.display(), e))?;
        let mut lines = content.lines();
        let header = lines
            .next()
            .map(|l| l.split('\t').map(str::to_string).collect())
            .unwrap_or_default();
        let rows = lines
            .filter(|l| !l.is_empty())
            .map(|l| l.split('\t').map(str::to_string).collect())
            .collect();
        Ok(Tsv { header, rows })
    }

    pub(super) fn col(&self, name: &str) -> Option<usize> {
        self.header.iter().position(|h| h == name)
    }

    /// Sum an integer-valued column across all rows (missing column → 0). Values
    /// are parsed leniently (a float is truncated) so a count column written by the
    /// report writer parses regardless of its exact formatting.
    pub(super) fn sum_u64(&self, name: &str) -> u64 {
        let Some(i) = self.col(name) else { return 0 };
        self.rows.iter().map(|r| parse_u64(r.get(i))).sum()
    }

    /// Count rows whose column equals `val` (missing column → 0).
    fn count_eq(&self, name: &str, val: &str) -> u64 {
        let Some(i) = self.col(name) else { return 0 };
        self.rows.iter().filter(|r| r.get(i).map(String::as_str) == Some(val)).count() as u64
    }

    /// Every parseable float in a column. The report writer renders NaN and null
    /// as an empty cell, so unparseable cells are simply skipped and a column of
    /// them yields an empty iterator (no extreme is reported).
    fn floats<'a>(&'a self, name: &str) -> impl Iterator<Item = f64> + 'a {
        let i = self.col(name);
        self.rows.iter().filter_map(move |r| r.get(i?)?.trim().parse::<f64>().ok())
    }

    fn min_f64(&self, name: &str) -> Option<f64> {
        self.floats(name).fold(None, |acc, v| Some(acc.map_or(v, |a: f64| a.min(v))))
    }

    fn max_f64(&self, name: &str) -> Option<f64> {
        self.floats(name).fold(None, |acc, v| Some(acc.map_or(v, |a: f64| a.max(v))))
    }
}

pub(super) fn parse_u64(cell: Option<&String>) -> u64 {
    let Some(s) = cell else { return 0 };
    let s = s.trim();
    s.parse::<u64>()
        .ok()
        .or_else(|| s.parse::<f64>().ok().map(|f| f.round() as u64))
        .unwrap_or(0)
}

// ── Counts and the intermediate page model ────────────────────────────────────

#[derive(Clone, Copy)]
struct Counts {
    platforms: u64,
    profiles: u64,
    obs: u64,
}

impl Counts {
    fn from_platform_tsv(t: &Tsv) -> Counts {
        Counts {
            platforms: t.rows.len() as u64,
            profiles: t.sum_u64("n_profiles"),
            obs: t.sum_u64("n_obs"),
        }
    }
}

/// Geographic extent of a stage, aggregated from the per-platform `longitude_min`
/// / `longitude_max` / `latitude_min` / `latitude_max` columns. Each field is
/// `None` when no platform reported a valid value for it.
#[derive(Clone, Copy)]
struct BBox {
    lon_min: Option<f64>,
    lon_max: Option<f64>,
    lat_min: Option<f64>,
    lat_max: Option<f64>,
}

/// A labelled accessor for one edge of a [`BBox`].
type BBoxField = (&'static str, fn(&BBox) -> Option<f64>);

impl BBox {
    fn from_platform_tsv(t: &Tsv) -> BBox {
        BBox {
            lon_min: t.min_f64("longitude_min"),
            lon_max: t.max_f64("longitude_max"),
            lat_min: t.min_f64("latitude_min"),
            lat_max: t.max_f64("latitude_max"),
        }
    }

    /// True when at least one extreme is known; an all-empty box is not worth a table.
    fn any(&self) -> bool {
        self.lon_min.is_some()
            || self.lon_max.is_some()
            || self.lat_min.is_some()
            || self.lat_max.is_some()
    }
}

pub(super) struct Table {
    pub(super) title: Option<String>,
    /// Optional prose under the table's title; empty for the unlabelled tables
    /// whose section description already explains them.
    pub(super) desc: String,
    pub(super) headers: Vec<String>,
    pub(super) rows: Vec<Vec<String>>,
}

pub(super) struct Section {
    pub(super) level: u8, // 1 = `#`, 2 = `##`
    pub(super) title: String,
    /// One or two generic sentences explaining what the stage did.
    pub(super) desc: String,
    pub(super) files: Vec<String>,
    pub(super) tables: Vec<Table>,
}

// ── Section prose ─────────────────────────────────────────────────────────────
// Generic across every region and dataset; anything region- or product-specific
// belongs in a `--note` passed by the caller.

const DESC_FILES: &str = "Coverage of the core measurement variables and the two profile-level \
    QC flags across the source NetCDF files. A file counts as having one if the variable is \
    present, regardless of how many of its values are valid. \"Extra parameters\" lists the \
    non-core variables seen in any file.";

const DESC_CONVERT: &str = "Counts after converting the source NetCDF files to Parquet and merging \
    them into one file. The merge sorts each profile's observations by increasing pressure and drops \
    observations without a pressure value (a profile with no pressure at all is dropped with them). \
    The upcast of a full down-and-up cast, found in the stored order before the merge, is kept apart \
    as a profile of its own (see Mark passes). No other profile is dropped yet. These are the \"original\" numbers every later stage is compared \
    against.";

const DESC_PRES_ORDER: &str = "Checks, before the merge, that pressure increases along each profile \
    in the order the source file stores it. A profile is counted when its pressure steps down between \
    two observations; missing pressures are skipped and a repeated pressure is fine. \"Reversed\" \
    profiles are stored from the bottom up, which the merge's sort by pressure puts right; \
    \"non-monotonic\" ones go both up and down, which can mean loops, spikes or misplaced levels, and \
    the sort hides them. Shares are of the profiles, platforms and files checked; profiles without \
    any pressure are not checked (the merge drops them). Nothing is removed here.";

const DESC_PRES_ORDER_PLATFORMS: &str = "The platforms with the most such profiles, at most 10; the \
    full list, and every profile with its time and position, are in the pressure-order reports.";

/// The Pressure order section lists at most this many platforms.
const PRES_ORDER_TOP: usize = 10;

const DESC_UPCAST: &str = "Every profile is marked as a downcast, an upcast, or mixed: two or more \
    passes of a cast in one profile, which sorting by pressure cannot make right. Mixed profiles are \
    kept whole and only marked (the `cast_pass` and `mixed_by` columns); nothing is repaired. Three \
    tests find them: the stored order of a source record goes down and up more than once (stored); \
    many levels repeat a pressure with a different temperature (repeated pressures); or the sorted \
    levels alternate between two smooth passes (interleaved passes). Full CTD casts, a downcast to \
    depth followed by an upcast back to the surface, are found in each file's stored order before \
    the merge, which would interleave the two passes, and their upcast is kept apart as a profile of \
    its own (or dropped, when the pipeline asks for it). A cast is found in one record (the levels \
    after the deepest one form the upcast), split over records of the same file, platform, time and \
    position, or, where the pressures cannot tell the passes apart, split by the records' direction \
    marks (A for the upcast). A cast stays whole, and mixed, when one of its passes would be left \
    without the temperature or salinity the other has (dropping all-NA profiles would drop it). A \
    pass counts when it has at least the minimum number of levels and spans at least the minimum \
    share of the record's pressure range and the minimum number of decibars. The stage runs after \
    the QC and region filters, so the counts are those of the data that is kept.";

const DESC_UPCAST_CASES: &str = "The casts by how they were found. \"Records\" counts the source \
    records of these casts, \"Upcast records\" those that form the upcast on their own, and the levels \
    are split between the downcast and the upcast. An upcast-only group, and a cast kept whole, have \
    no separate upcast.";

const DESC_UPCAST_LARGEST: &str = "The casts with the largest upcasts, at most 10, for checking by \
    hand: the source file, its records (the upcast records in the next column), the time, and the \
    pressure range of the downcast.";

/// The Full casts section lists at most this many of the largest casts.
const UPCAST_TOP: usize = 10;

const DESC_UPCAST_PLATFORMS: &str = "The platforms with the most upcast levels, at most 10; the full \
    list, and every cast with its records, time and position, are in the cast reports.";

const DESC_PASSES: &str = "Profiles by mark after this stage. A mixed profile can be found by more \
    than one test, so the test counts can add up to more than the mixed profiles.";

const DESC_PASS_ISSUES: &str = "Profiles whose passes a user cannot tell apart from the file \
    (`pass_severity`, `pass_reason`). Every mixed profile is an error: one direction mark per record \
    cannot describe two passes, and the reason says how the file marks it (no direction variable, \
    fill value, U, one A or D for several passes, several marks). A down or up profile is a warning \
    when its rows carry several marks, when a down profile is marked A or an up profile D, or when an \
    up profile has no A or D. A profile can have several reasons.";

const DESC_PASSES_PLATFORMS: &str = "The platforms with the most mixed profiles, at most 10; every up \
    and mixed profile, with the tests' measures, is in the marks report.";

const DESC_DATA_MODE: &str = "Observations per data mode for each parameter: real-time (R), \
    adjusted in real time (A), or delayed mode (D), as recorded in the source files. Percentages \
    are shares of all observations. Unknown counts observations with no data mode: a fill value in \
    the source file, a file without data-mode information, or a parameter the file does not have.";

const DESC_CLEANING: &str = "Stages that drop whole profiles that are unusable or out of scope, and \
    the upcast levels of full casts. They run in the order below, each on the output of the previous one, so the counts fall \
    monotonically.";

const DESC_DROPQC: &str = "Drops whole profiles whose profile-level quality flags are bad. \
    A profile is kept only if both its time and position QC are good (flag 1) or absent. Many \
    files ship no profile-level QC, and those profiles are kept.";

const DESC_DROPNA: &str = "Drops whole profiles that carry no valid measurement at all in any one \
    of temperature, salinity, or pressure. A profile is kept only if each of the three has at \
    least one valid observation.";

const DESC_FILTER: &str = "Keeps only the profiles whose position falls inside the region's \
    bounding box. A profile with a missing position counts as outside and is dropped.";

const DESC_BBOX: &str = "Geographic extent of the profiles that survived the filter, in decimal \
    degrees. The \"Original\" column, when present, is the extent of the converted data before any \
    cleaning stage ran, so the two columns show how much the bounding box tightened. Profiles with \
    a missing position are ignored.";

const DESC_DEDUP: &str = "Stages that find and remove profiles measuring the same time and place. \
    Profiles match on date and rounded longitude/latitude. The platform is not part of the key, \
    so duplicates are found across platforms as well as within one.";

const DESC_MARKDUP: &str = "Flags every profile that shares its (date, position) key with at least \
    one other. Nothing is removed here, so the counts match the previous stage; \"Duplicate \
    profiles\" is the pool the next stage picks a survivor from.";

const DESC_DUPS_WITHIN: &str = "Duplicate groups whose profiles all carry the same platform code: \
    one platform reporting the same cast more than once. Percentages are shares of all duplicate \
    profiles.";

const DESC_DUPS_ACROSS: &str = "Duplicate groups whose profiles carry two or more different \
    platform codes: the same cast reaching the archive under more than one platform, typically \
    via overlapping products. Percentages are shares of all duplicate profiles.";

const DESC_GROUP_SIZES: &str = "How many profiles each duplicate group holds. A group of 2 is a \
    cast recorded twice; larger groups are the same cast repeated more often. Sizes above 10 are \
    pooled into the final row.";

const DESC_REMOVE_DUPS: &str = "Keeps one profile per duplicate key and drops the rest. The \
    survivor is the profile with the most observations, with ties broken by first appearance. \
    Profiles with no key (missing time or position) are never treated as duplicates and \
    always survive.";

const DESC_COMPARE: &str = "How this product compares with the other products covering the same \
    region. Each other product is measured with this one as the reference: how many of this product's \
    platforms and profiles it also holds, with profiles matched on date and rounded \
    longitude/latitude. Coverage is one-directional, so a product that contains this one covers it \
    fully while this one covers only part of it.";

const DESC_COMPARE_TOTALS: &str = "This product's own totals, the denominators the coverage below is \
    measured against. \"Profiles without a key\" have a missing time or position, so they can never \
    be matched and are counted against coverage.";

const DESC_COMPARE_COVERAGE: &str = "One row per other product. \"Platform coverage\" is the share of \
    this product's platforms the other also has; \"Profile coverage\" the share of its profiles. Among \
    the profiles found in both, \"Same obs\" carry the same number of observations in each product and \
    \"Diff obs\" differ, which separates the same profiles cleaned differently from genuinely different \
    ones; \"Obs agreement\" is the share of matched profiles that are the same.";

// ── Section assembly ──────────────────────────────────────────────────────────

fn build_sections(p: &StemPaths, stem: &str) -> Result<Vec<Section>, Box<dyn Error>> {
    let counts_of = |path: &Path| -> Result<Option<Counts>, Box<dyn Error>> {
        if path.exists() {
            Ok(Some(Counts::from_platform_tsv(&Tsv::read(path)?)))
        } else {
            Ok(None)
        }
    };

    // Baseline for the "% of original" / "Deleted" columns: the Conversion counts
    // if present, else the earliest stage that is.
    let mut baseline = None;
    for sp in [&p.convert, &p.dropqc, &p.filter, &p.droppres, &p.dropna, &p.markdup, &p.dedup] {
        if let Some(c) = counts_of(sp)? {
            baseline = Some(c);
            break;
        }
    }

    // The deduplication stages ran on the cleaned data, so they are also compared
    // against the *last* cleaning stage present. If no cleaning stage ran, there is
    // nothing to compare against beyond the original and the columns are omitted.
    let mut cleaned = None;
    for sp in [&p.dropna, &p.droppres, &p.filter, &p.dropqc] {
        if let Some(c) = counts_of(sp)? {
            cleaned = Some(c);
            break;
        }
    }

    let mut sections = Vec::new();

    // 1. File summary (from the header YAML report).
    if p.yaml.exists() {
        sections.push(file_summary_section(&Tsv::read(&p.yaml)?, path_str(&p.yaml)));
    }

    // 2. Conversion (baseline counts, no deletion columns), plus the data-mode
    //    breakdown when the report carries the per-code counts.
    if p.convert.exists() {
        let t = Tsv::read(&p.convert)?;
        let c = Counts::from_platform_tsv(&t);
        let mut tables = vec![counts_table(c)];
        tables.extend(data_mode_table(&t, c.obs));
        sections.push(Section {
            level: 1,
            title: "Conversion".into(),
            desc: DESC_CONVERT.into(),
            files: vec![path_str(&p.convert)],
            tables,
        });
    }

    // 2b. Pressure order of the per-file data the merge was built from.
    if let Some(s) = pres_order_section(p)? {
        sections.push(s);
    }

    // 2c. The records' direction marks against their stored pressures.
    if let Some(s) = direction_section(p)? {
        sections.push(s);
    }

    // The pre-filter extent the "Filter by region" bounding box is compared against:
    // the converted data, matching what "original" means everywhere else on the page.
    let orig_bbox = if p.convert.exists() {
        Some(BBox::from_platform_tsv(&Tsv::read(&p.convert)?))
    } else {
        None
    };

    // 3. Cleaning (Drop bad QC → Filter by region → Mark passes → Drop all-NA).
    let mut cleaning = Vec::new();
    for (title, desc, path) in [
        ("Drop bad QC", DESC_DROPQC, &p.dropqc),
        ("Filter by region", DESC_FILTER, &p.filter),
        ("Mark passes", DESC_UPCAST, &p.droppres),
        ("Drop all-NA profiles", DESC_DROPNA, &p.dropna),
    ] {
        if title == "Mark passes" {
            let counts = counts_of(path)?;
            let detail = upcast_tables(p)?;
            let marks = pass_tables(p)?;
            if counts.is_none() && detail.is_none() && marks.is_none() {
                continue;
            }
            let mut tables = Vec::new();
            let mut files = Vec::new();
            if let Some(c) = counts {
                tables.push(stage_table(c, baseline, None));
                files.push(path_str(path));
            }
            for (t, f) in marks.into_iter().chain(detail) {
                tables.extend(t);
                files.extend(f);
            }
            cleaning.push(Section { level: 2, title: title.into(), desc: desc.into(), files, tables });
            continue;
        }
        if let Some(c) = counts_of(path)? {
            let mut tables = vec![stage_table(c, baseline, None)];
            // Only the filter stage moves the bounding box on purpose, so only it
            // gets the extent table.
            if title == "Filter by region" {
                let kept = BBox::from_platform_tsv(&Tsv::read(path)?);
                if kept.any() {
                    tables.push(bbox_table(kept, orig_bbox.filter(BBox::any)));
                }
            }
            cleaning.push(Section {
                level: 2,
                title: title.into(),
                desc: desc.into(),
                files: vec![path_str(path)],
                tables,
            });
        }
    }
    if !cleaning.is_empty() {
        sections.push(parent_section("Cleaning", DESC_CLEANING));
        sections.extend(cleaning);
    }

    // 4. Deduplication (Mark duplicates → Remove duplicates).
    let mut dedup = Vec::new();
    if p.markdup.exists() {
        dedup.push(markdup_section(p, baseline, cleaned)?);
    }
    if let Some(c) = counts_of(&p.dedup)? {
        dedup.push(Section {
            level: 2,
            title: "Remove duplicates".into(),
            desc: DESC_REMOVE_DUPS.into(),
            files: vec![path_str(&p.dedup)],
            tables: vec![stage_table(c, baseline, cleaned)],
        });
    }
    if !dedup.is_empty() {
        sections.push(parent_section("Deduplication", DESC_DEDUP));
        sections.extend(dedup);
    }

    // 5. Comparison against the other products of the same region (compare TSVs
    //    that name this stem as the reference). Last on the page because it
    //    compares the final product against its siblings.
    if let Some(cmp) = compare_section(&p.compare_dir, stem)? {
        sections.push(cmp);
    }

    Ok(sections)
}

/// One comparison row where this stem is the reference, reduced to the counts the
/// summary shows. Percentages are recomputed from these, so the compare TSV's own
/// percentage formatting is never relied on.
struct CompareRow {
    compared: String,
    ref_platforms: u64,
    common_platforms: u64,
    ref_profiles: u64,
    ref_unkeyed: u64,
    matched_profiles: u64,
    same_nobs: u64,
    diff_nobs: u64,
    ref_observations: u64,
}

/// Scan `dir` (`report/compare/`) for every `compare` TSV row whose `reference`
/// column equals `stem`, and build a "Comparison" section from them. Returns `None`
/// when the directory is absent or no row references this stem, so a pipeline that
/// never ran `compare` still produces a valid page.
fn compare_section(dir: &Path, stem: &str) -> Result<Option<Section>, Box<dyn Error>> {
    if !dir.is_dir() {
        return Ok(None);
    }

    // Deterministic order so the source-file list and rows are stable across runs.
    let mut paths: Vec<PathBuf> = std::fs::read_dir(dir)?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().and_then(|s| s.to_str()) == Some("tsv"))
        .collect();
    paths.sort();

    let mut rows: Vec<CompareRow> = Vec::new();
    let mut files: Vec<String> = Vec::new();
    for path in &paths {
        let t = Tsv::read(path)?;
        let Some(ri) = t.col("reference") else { continue };
        let ci = t.col("compared");
        let cell = |r: &[String], name: &str| -> u64 {
            t.col(name).map(|i| parse_u64(r.get(i))).unwrap_or(0)
        };
        let mut used = false;
        for r in &t.rows {
            if r.get(ri).map(String::as_str) != Some(stem) {
                continue;
            }
            rows.push(CompareRow {
                compared: ci.and_then(|i| r.get(i)).cloned().unwrap_or_default(),
                ref_platforms: cell(r, "ref_platforms"),
                common_platforms: cell(r, "common_platforms"),
                ref_profiles: cell(r, "ref_profiles"),
                ref_unkeyed: cell(r, "ref_unkeyed_profiles"),
                matched_profiles: cell(r, "matched_profiles"),
                same_nobs: cell(r, "same_nobs"),
                diff_nobs: cell(r, "diff_nobs"),
                ref_observations: cell(r, "ref_observations"),
            });
            used = true;
        }
        if used {
            files.push(path_str(path));
        }
    }

    if rows.is_empty() {
        return Ok(None);
    }
    rows.sort_by(|a, b| a.compared.cmp(&b.compared));

    // The reference totals are a property of this stem, so they are identical on
    // every row; take them from the first.
    let first = &rows[0];
    let totals = Table {
        title: Some("This product".into()),
        desc: DESC_COMPARE_TOTALS.into(),
        headers: vec!["Metric".into(), "Count".into()],
        rows: vec![
            vec!["Platforms".into(), fmt_int(first.ref_platforms)],
            vec!["Profiles".into(), fmt_int(first.ref_profiles)],
            vec!["Profiles without a key".into(), fmt_int(first.ref_unkeyed)],
            vec!["Observations".into(), fmt_int(first.ref_observations)],
        ],
    };

    let coverage_rows = rows
        .iter()
        .map(|c| {
            vec![
                c.compared.clone(),
                fmt_int(c.common_platforms),
                fmt_pct(pct(c.common_platforms, c.ref_platforms)),
                fmt_int(c.matched_profiles),
                fmt_pct(pct(c.matched_profiles, c.ref_profiles)),
                fmt_int(c.same_nobs),
                fmt_int(c.diff_nobs),
                fmt_pct(pct(c.same_nobs, c.matched_profiles)),
            ]
        })
        .collect();
    let coverage = Table {
        title: Some("Coverage of other products".into()),
        desc: DESC_COMPARE_COVERAGE.into(),
        headers: [
            "Compared with",
            "Common platforms",
            "Platform coverage",
            "Matched profiles",
            "Profile coverage",
            "Same obs",
            "Diff obs",
            "Obs agreement",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect(),
        rows: coverage_rows,
    };

    Ok(Some(Section {
        level: 1,
        title: "Comparison".into(),
        desc: DESC_COMPARE.into(),
        files,
        tables: vec![totals, coverage],
    }))
}

/// "Pressure order" from the `checkpres` summary (totals) and platforms TSVs.
/// `None` when the summary is absent.
fn pres_order_section(p: &StemPaths) -> Result<Option<Section>, Box<dyn Error>> {
    if !p.checkpres.exists() {
        return Ok(None);
    }
    let t = Tsv::read(&p.checkpres)?;
    let get = |name: &str| t.sum_u64(name);
    let (profiles, bad) = (get("n_profiles"), get("n_bad_profiles"));
    let (platforms, files) = (get("n_platforms"), get("n_files"));
    let mut tables = vec![Table {
        title: None,
        desc: String::new(),
        headers: vec!["Metric".into(), "Count".into(), "Share".into()],
        rows: vec![
            vec!["Profiles checked".into(), fmt_int(profiles), String::new()],
            vec!["Profiles without pressure (not checked)".into(), fmt_int(get("n_no_pres")), String::new()],
            vec!["Profiles with decreasing pressure".into(), fmt_int(bad), fmt_pct(pct(bad, profiles))],
            vec!["of which reversed".into(), fmt_int(get("n_reversed")), fmt_pct(pct(get("n_reversed"), profiles))],
            vec![
                "of which non-monotonic".into(),
                fmt_int(get("n_non_monotonic")),
                fmt_pct(pct(get("n_non_monotonic"), profiles)),
            ],
            vec![
                "Platforms with such profiles".into(),
                fmt_int(get("n_bad_platforms")),
                fmt_pct(pct(get("n_bad_platforms"), platforms)),
            ],
            vec!["Files with such profiles".into(), fmt_int(get("n_bad_files")), fmt_pct(pct(get("n_bad_files"), files))],
        ],
    }];
    let mut file_list = vec![path_str(&p.checkpres)];

    if bad > 0 && p.checkpres_platforms.exists() {
        let pt = Tsv::read(&p.checkpres_platforms)?;
        let cell = |r: &[String], name: &str| pt.col(name).and_then(|i| r.get(i)).cloned().unwrap_or_default();
        let num = |r: &[String], name: &str| pt.col(name).map(|i| parse_u64(r.get(i))).unwrap_or(0);
        let mut rows: Vec<&Vec<String>> = pt.rows.iter().collect();
        rows.sort_by(|a, b| {
            num(b, "n_bad_profiles").cmp(&num(a, "n_bad_profiles")).then_with(|| cell(a, "platform_code").cmp(&cell(b, "platform_code")))
        });
        let body: Vec<Vec<String>> = rows
            .iter()
            .take(PRES_ORDER_TOP)
            .map(|r| {
                vec![
                    cell(r, "platform_code"),
                    fmt_int(num(r, "n_bad_profiles")),
                    fmt_pct(pct(num(r, "n_bad_profiles"), num(r, "n_profiles"))),
                    fmt_int(num(r, "n_reversed")),
                    fmt_int(num(r, "n_non_monotonic")),
                    cell(r, "first_date"),
                    cell(r, "last_date"),
                ]
            })
            .collect();
        if !body.is_empty() {
            tables.push(Table {
                title: Some("Platforms".into()),
                desc: DESC_PRES_ORDER_PLATFORMS.into(),
                headers: ["Platform", "Profiles", "% of its profiles", "Reversed", "Non-monotonic", "First", "Last"]
                    .iter()
                    .map(|s| s.to_string())
                    .collect(),
                rows: body,
            });
            file_list.push(path_str(&p.checkpres_platforms));
        }
    }

    Ok(Some(Section { level: 1, title: "Pressure order".into(), desc: DESC_PRES_ORDER.into(), files: file_list, tables }))
}

// ── Direction marks ───────────────────────────────────────────────────────────

const DESC_DIRECTION: &str = "The direction mark each source record carries in the file \
    (`DIRECTION`: A ascending, D descending, U unknown), set against the order of its stored \
    pressures: a record is stored going down when its last pressure is deeper than its first, going \
    up when it is shallower, and flat when they are equal. A mark disagrees when an A record is \
    stored going down or a D record going up. ctddump reports the marks but never uses them: which \
    pass of a full cast is kept is decided from the pressures. The counts are over whole source \
    files, before the QC and region filters; a record is one profile of one file, before the merge.";

const DESC_DIRECTION_FILES: &str = "Source files with and without a direction variable. A \
    record of a file with the variable can still hold the fill value in its cell.";

const DESC_DIRECTION_STORED: &str = "Each mark against the stored order. \"Disagree\" is the A \
    records stored going down and the D records stored going up, as a share of the records with \
    that mark.";

const DESC_DIRECTION_PLATFORMS: &str = "The platforms with the most records whose mark disagrees \
    with the stored order, at most 10; every platform is in the direction report.";

/// The Direction marks section lists at most this many platforms.
const DIRECTION_TOP: usize = 10;

/// The marks, in table order: `fill` is a fill cell, `none` a file with no
/// direction variable (as `direction.tsv` writes them from 0.42).
pub(super) const MARKS: [(&str, &str); 5] = [
    ("A", "A (ascending)"),
    ("D", "D (descending)"),
    ("U", "U (unknown)"),
    ("fill", "Fill value"),
    ("none", "No variable"),
];

/// `n` as a share of `base`, like [`fmt_pct`], but `<0.1%` for a nonzero count
/// that would round to `0.0%`, so a handful of records does not read as none.
pub(super) fn fmt_share(n: u64, base: u64) -> String {
    let v = pct(n, base);
    if n > 0 && v < 0.05 { "<0.1%".to_string() } else { fmt_pct(v) }
}

/// Records of one mark (or of one platform and mark) by stored order.
#[derive(Default, Clone, Copy)]
pub(super) struct Stored {
    pub(super) down: u64,
    pub(super) up: u64,
    pub(super) flat: u64,
    pub(super) no_pres: u64,
}

impl Stored {
    pub(super) fn total(&self) -> u64 {
        self.down + self.up + self.flat + self.no_pres
    }
}

/// The records a mark disagrees with: A stored going down, D stored going up.
pub(super) fn disagree(mark: &str, s: &Stored) -> Option<u64> {
    match mark {
        "A" => Some(s.down),
        "D" => Some(s.up),
        _ => None,
    }
}

/// A `direction.tsv` read back: by mark, and by platform and mark.
#[derive(Default)]
pub(super) struct Directions {
    pub(super) by_mark: BTreeMap<String, Stored>,
    pub(super) by_platform: BTreeMap<String, BTreeMap<String, Stored>>,
}

impl Directions {
    pub(super) fn read(path: &Path) -> Result<Directions, Box<dyn Error>> {
        let t = Tsv::read(path)?;
        let cell = |r: &[String], name: &str| t.col(name).and_then(|i| r.get(i)).cloned().unwrap_or_default();
        let mut d = Directions::default();
        for r in &t.rows {
            let n = t.col("n_records").map(|i| parse_u64(r.get(i))).unwrap_or(0);
            // Before 0.42 both a fill cell and a missing variable were "": count
            // it as no variable, which most such records are.
            let mark = match cell(r, "direction") {
                m if m.is_empty() => "none".to_string(),
                m => m,
            };
            let add = |s: &mut Stored| match cell(r, "stored").as_str() {
                "down" => s.down += n,
                "up" => s.up += n,
                "flat" => s.flat += n,
                _ => s.no_pres += n,
            };
            add(d.by_mark.entry(mark.clone()).or_default());
            add(d.by_platform.entry(cell(r, "platform_code")).or_default().entry(mark).or_default());
        }
        Ok(d)
    }

    pub(super) fn records(&self) -> u64 {
        self.by_mark.values().map(Stored::total).sum()
    }

    pub(super) fn of(&self, mark: &str) -> Stored {
        self.by_mark.get(mark).copied().unwrap_or_default()
    }

    /// Whether any record carries a mark.
    pub(super) fn any_mark(&self) -> bool {
        self.by_mark.iter().any(|(m, s)| matches!(m.as_str(), "A" | "D" | "U") && s.total() > 0)
    }
}

fn direction_section(p: &StemPaths) -> Result<Option<Section>, Box<dyn Error>> {
    if !p.direction.exists() {
        return Ok(None);
    }
    let d = Directions::read(&p.direction)?;
    let total = d.records();
    let mut tables = vec![Table {
        title: None,
        desc: String::new(),
        headers: ["Mark", "Records", "Share"].iter().map(|s| s.to_string()).collect(),
        rows: MARKS
            .iter()
            .map(|(m, label)| {
                let n = d.of(m).total();
                vec![label.to_string(), fmt_int(n), fmt_share(n, total)]
            })
            .chain(std::iter::once(vec!["All records".into(), fmt_int(total), String::new()]))
            .collect(),
    }];
    let mut files = vec![path_str(&p.direction)];
    if p.direction_files.exists() {
        let t = Tsv::read(&p.direction_files)?;
        let cell = |r: &[String], name: &str| t.col(name).and_then(|i| r.get(i)).cloned().unwrap_or_default();
        let num = |r: &[String], name: &str| t.col(name).map(|i| parse_u64(r.get(i))).unwrap_or(0);
        let mut with: BTreeSet<String> = BTreeSet::new();
        let mut all: BTreeSet<String> = BTreeSet::new();
        let (mut fill, mut fill_files) = (0u64, BTreeSet::new());
        for r in &t.rows {
            let f = cell(r, "filename");
            if cell(r, "direction_variable") == "yes" {
                with.insert(f.clone());
            }
            if num(r, "n_fill") > 0 {
                fill += num(r, "n_fill");
                fill_files.insert(f.clone());
            }
            all.insert(f);
        }
        tables.push(Table {
            title: Some("Files".into()),
            desc: DESC_DIRECTION_FILES.into(),
            headers: ["Files", "Count"].iter().map(|s| s.to_string()).collect(),
            rows: vec![
                vec!["With a direction variable".into(), fmt_int(with.len() as u64)],
                vec!["Without one".into(), fmt_int((all.len() - with.len()) as u64)],
                vec!["With a fill cell".into(), fmt_int(fill_files.len() as u64)],
                vec!["Records with a fill cell".into(), fmt_int(fill)],
            ],
        });
        files.push(path_str(&p.direction_files));
    }
    if d.any_mark() {
        let rows = MARKS
            .iter()
            .filter(|(m, _)| d.of(m).total() > 0)
            .map(|(m, label)| {
                let s = d.of(m);
                let (dis, share) = match disagree(m, &s) {
                    Some(n) => (fmt_int(n), fmt_share(n, s.total())),
                    None => (String::new(), String::new()),
                };
                vec![
                    label.to_string(),
                    fmt_int(s.total()),
                    fmt_int(s.down),
                    fmt_int(s.up),
                    fmt_int(s.flat),
                    fmt_int(s.no_pres),
                    dis,
                    share,
                ]
            })
            .collect();
        tables.push(Table {
            title: Some("Marks against the stored pressures".into()),
            desc: DESC_DIRECTION_STORED.into(),
            headers: ["Mark", "Records", "Stored down", "Stored up", "Flat", "No pressure", "Disagree", "Share"]
                .iter()
                .map(|s| s.to_string())
                .collect(),
            rows,
        });

        let mut plats: Vec<(&String, Stored, Stored, u64)> = d
            .by_platform
            .iter()
            .map(|(code, m)| {
                let (a, dd) = (m.get("A").copied().unwrap_or_default(), m.get("D").copied().unwrap_or_default());
                (code, a, dd, a.down + dd.up)
            })
            .filter(|x| x.3 > 0)
            .collect();
        plats.sort_by(|x, y| y.3.cmp(&x.3).then_with(|| x.0.cmp(y.0)));
        if !plats.is_empty() {
            tables.push(Table {
                title: Some("Platforms".into()),
                desc: DESC_DIRECTION_PLATFORMS.into(),
                headers: ["Platform", "A", "A stored down", "A stored up", "D", "D stored up"]
                    .iter()
                    .map(|s| s.to_string())
                    .collect(),
                rows: plats
                    .iter()
                    .take(DIRECTION_TOP)
                    .map(|(code, a, dd, _)| {
                        vec![
                            code.to_string(),
                            fmt_int(a.total()),
                            fmt_int(a.down),
                            fmt_int(a.up),
                            fmt_int(dd.total()),
                            fmt_int(dd.up),
                        ]
                    })
                    .collect(),
            });
        }
    }
    Ok(Some(Section {
        level: 1,
        title: "Direction marks".into(),
        desc: DESC_DIRECTION.into(),
        files,
        tables,
    }))
}

/// The "Drop upcasts" tables, from the summary, profiles and platforms TSVs
/// written by `droppres --report`, with the settings from markpres's summary.
/// Returns the tables and their files; `None` when the summary is absent.
/// Tables and the files they came from.
type TablesAndFiles = (Vec<Table>, Vec<String>);

fn upcast_tables(p: &StemPaths) -> Result<Option<TablesAndFiles>, Box<dyn Error>> {
    if !p.upcast.exists() {
        return Ok(None);
    }
    let t = Tsv::read(&p.upcast)?;
    let get = |name: &str| t.sum_u64(name);
    let m = if p.upcast_settings.exists() { Some(Tsv::read(&p.upcast_settings)?) } else { None };
    let first = |name: &str| {
        m.as_ref()
            .and_then(|m| m.col(name).and_then(|i| m.rows.first().and_then(|r| r.get(i))).cloned())
            .unwrap_or_default()
    };
    // markpres's mode says whether casts were looked for; markpass's what was
    // done with their upcasts (a 0.38 to 0.40 tree has no markpass summary: dropped).
    let mode = first("upcast");
    let action = if p.passes.exists() {
        let s = Tsv::read(&p.passes)?;
        s.col("upcast").and_then(|i| s.rows.first().and_then(|r| r.get(i)).cloned()).unwrap_or_default()
    } else {
        "drop".to_string()
    };
    let kept = action == "keep";
    let mut rows = vec![
        vec![
            "Upcasts".into(),
            match (mode.as_str(), kept) {
                ("keep", _) => "not looked for (sorted with the downcast)".into(),
                (_, true) => "kept, as profiles of their own".into(),
                ("", false) => "dropped (settings not known)".into(),
                _ => "dropped".into(),
            },
        ],
        vec!["Minimum levels per pass".into(), first("min_upcast_levels")],
        vec!["Minimum rise (share of the pressure range)".into(), first("min_upcast_rise")],
        vec!["Minimum rise (dbar)".into(), first("min_upcast_dbar")],
        vec!["Full casts in one record".into(), fmt_int(get("n_one_record"))],
        vec!["Casts split over records".into(), fmt_int(get("n_split_records"))],
        vec!["Groups with upcast records only (kept)".into(), fmt_int(get("n_up_only"))],
        vec!["Casts split by direction marks".into(), fmt_int(get("n_split_by_mark"))],
        vec!["Casts kept whole (temperature or salinity only in the upcast)".into(), fmt_int(get("n_kept_whole"))],
        vec![if kept { "Upcast records kept apart" } else { "Upcast records dropped" }.into(), fmt_int(get("n_records_dropped"))],
        vec![if kept { "Upcast levels kept apart" } else { "Upcast levels dropped" }.into(), fmt_int(get("n_levels_dropped"))],
        vec!["Platforms with such casts".into(), fmt_int(get("n_platforms"))],
        vec!["Files with such casts".into(), fmt_int(get("n_files"))],
    ];
    if mode == "keep" {
        rows.truncate(1);
    }
    if mode.is_empty() {
        rows.retain(|r| !r[0].starts_with("Minimum"));
    }
    let mut tables = vec![Table {
        title: None,
        desc: String::new(),
        headers: vec!["Metric".into(), "Value".into()],
        rows,
    }];
    let mut file_list = vec![path_str(&p.upcast)];
    if m.is_some() {
        file_list.push(path_str(&p.upcast_settings));
    }

    if mode != "keep" && p.upcast_profiles.exists() {
        let pt = Tsv::read(&p.upcast_profiles)?;
        if !pt.rows.is_empty() {
            tables.extend(upcast_case_tables(&pt));
            file_list.push(path_str(&p.upcast_profiles));
        }
    }

    if p.upcast_platforms.exists() {
        let pt = Tsv::read(&p.upcast_platforms)?;
        let cell = |r: &[String], name: &str| pt.col(name).and_then(|i| r.get(i)).cloned().unwrap_or_default();
        let num = |r: &[String], name: &str| pt.col(name).map(|i| parse_u64(r.get(i))).unwrap_or(0);
        let mut prow: Vec<&Vec<String>> = pt.rows.iter().collect();
        prow.sort_by(|a, b| {
            num(b, "n_levels_dropped")
                .cmp(&num(a, "n_levels_dropped"))
                .then_with(|| cell(a, "platform_code").cmp(&cell(b, "platform_code")))
        });
        let body: Vec<Vec<String>> = prow
            .iter()
            .take(PRES_ORDER_TOP)
            .map(|r| {
                vec![
                    cell(r, "platform_code"),
                    fmt_int(num(r, "n_one_record")),
                    fmt_int(num(r, "n_split_records")),
                    fmt_int(num(r, "n_up_only")),
                    fmt_int(num(r, "n_kept_whole")),
                    fmt_int(num(r, "n_levels_dropped")),
                    cell(r, "first_date"),
                    cell(r, "last_date"),
                ]
            })
            .collect();
        if !body.is_empty() {
            tables.push(Table {
                title: Some("Platforms".into()),
                desc: DESC_UPCAST_PLATFORMS.into(),
                headers: ["Platform", "In one record", "Split", "Upcast only", "Kept whole", "Upcast levels", "First", "Last"]
                    .iter()
                    .map(|s| s.to_string())
                    .collect(),
                rows: body,
            });
            file_list.push(path_str(&p.upcast_platforms));
        }
    }

    Ok(Some((tables, file_list)))
}

/// The "Profiles by pass" and mixed-platform tables, from the summary and
/// platforms TSVs that `markpass --pass-report` writes; `None` without them.
fn pass_tables(p: &StemPaths) -> Result<Option<TablesAndFiles>, Box<dyn Error>> {
    if !p.passes.exists() {
        return Ok(None);
    }
    let t = Tsv::read(&p.passes)?;
    let get = |name: &str| t.sum_u64(name);
    let n = get("n_profiles");
    let share = |v: u64| if n > 0 { format!("{:.2}%", 100.0 * v as f64 / n as f64) } else { String::new() };
    let row = |label: &str, v: u64| vec![label.to_string(), fmt_int(v), share(v)];
    let mut tables = vec![Table {
        title: Some("Profiles by pass".into()),
        desc: DESC_PASSES.into(),
        headers: vec!["Mark".into(), "Profiles".into(), "Share".into()],
        rows: vec![
            row("Down", get("n_down")),
            row("Up", get("n_up")),
            row("Mixed", get("n_mixed")),
            row("Mixed: stored order", get("n_stored")),
            row("Mixed: repeated pressures", get("n_repeat")),
            row("Mixed: interleaved passes", get("n_zigzag")),
            row("Mixed: two branches", get("n_branches")),
            row("Mixed: dense passes", get("n_dense")),
            row("All profiles", n),
        ],
    }];
    // Severity and reason (0.42 on): absent from older reports.
    if t.col("n_error").is_some() {
        let labels = [
            ("error", "Errors (mixed)"),
            ("warning", "Warnings"),
            ("error_no_variable", "Error: no direction variable"),
            ("error_fill", "Error: fill value"),
            ("error_unknown", "Error: marked U"),
            ("error_one_mark", "Error: one mark for several passes"),
            ("error_several_marks", "Error: several marks"),
            ("warning_several_marks", "Warning: several marks"),
            ("warning_against_order", "Warning: mark against the order"),
            ("warning_up_unmarked", "Warning: upcast with no A or D"),
        ];
        tables.push(Table {
            title: Some("Passes the direction marks do not describe".into()),
            desc: DESC_PASS_ISSUES.into(),
            headers: ["Severity and reason", "Profiles", "Share", "Platforms"].iter().map(|s| s.to_string()).collect(),
            rows: labels
                .iter()
                .map(|(k, label)| {
                    let v = get(&format!("n_{k}"));
                    vec![label.to_string(), fmt_int(v), share(v), fmt_int(get(&format!("platforms_{k}")))]
                })
                .collect(),
        });
    }
    let mut files = vec![path_str(&p.passes)];
    if p.passes_platforms.exists() {
        let pt = Tsv::read(&p.passes_platforms)?;
        let cell = |r: &[String], name: &str| pt.col(name).and_then(|i| r.get(i)).cloned().unwrap_or_default();
        let num = |r: &[String], name: &str| pt.col(name).map(|i| parse_u64(r.get(i))).unwrap_or(0);
        let mut prow: Vec<&Vec<String>> = pt.rows.iter().filter(|r| num(r, "n_mixed") > 0).collect();
        prow.sort_by(|a, b| {
            num(b, "n_mixed").cmp(&num(a, "n_mixed")).then_with(|| cell(a, "platform_code").cmp(&cell(b, "platform_code")))
        });
        let body: Vec<Vec<String>> = prow
            .iter()
            .take(PRES_ORDER_TOP)
            .map(|r| {
                ["n_profiles", "n_up", "n_mixed", "n_stored", "n_repeat", "n_zigzag", "n_branches", "n_dense", "n_warning"]
                    .iter()
                    .fold(vec![cell(r, "platform_code")], |mut v, c| {
                        v.push(fmt_int(num(r, c)));
                        v
                    })
            })
            .collect();
        if !body.is_empty() {
            tables.push(Table {
                title: Some("Platforms with mixed profiles".into()),
                desc: DESC_PASSES_PLATFORMS.into(),
                headers: [
                    "Platform",
                    "Profiles",
                    "Up",
                    "Mixed",
                    "Stored order",
                    "Repeated pressures",
                    "Interleaved",
                    "Two branches",
                    "Dense",
                    "Warnings",
                ]
                    .iter()
                    .map(|s| s.to_string())
                    .collect(),
                rows: body,
            });
            files.push(path_str(&p.passes_platforms));
        }
    }
    Ok(Some((tables, files)))
}

/// "By case" and "Largest casts" tables from the upcast profiles TSV.
fn upcast_case_tables(pt: &Tsv) -> Vec<Table> {
    let cell = |r: &[String], name: &str| pt.col(name).and_then(|i| r.get(i)).cloned().unwrap_or_default();
    let num = |r: &[String], name: &str| pt.col(name).map(|i| parse_u64(r.get(i))).unwrap_or(0);
    let n_records = |r: &[String], name: &str| cell(r, name).split(',').filter(|s| !s.is_empty()).count() as u64;

    let mut by_case = Vec::new();
    for (case, label) in [
        ("one_record", "Full cast in one record"),
        ("split_records", "Split over records"),
        ("up_only", "Upcast records only"),
        ("split_by_mark", "Split by direction marks"),
        ("kept_whole", "Kept whole"),
    ] {
        let rows: Vec<&Vec<String>> = pt.rows.iter().filter(|r| cell(r, "case") == case).collect();
        if rows.is_empty() {
            continue;
        }
        let sum = |f: &dyn Fn(&[String]) -> u64| rows.iter().map(|r| f(r)).sum::<u64>();
        by_case.push(vec![
            label.to_string(),
            fmt_int(rows.len() as u64),
            fmt_int(sum(&|r| n_records(r, "profile_no"))),
            fmt_int(sum(&|r| n_records(r, "profile_no_dropped"))),
            fmt_int(sum(&|r| num(r, "n_kept"))),
            fmt_int(sum(&|r| num(r, "n_dropped"))),
        ]);
    }
    let mut tables = vec![Table {
        title: Some("By case".into()),
        desc: DESC_UPCAST_CASES.into(),
        headers: ["Case", "Casts", "Records", "Upcast records", "Downcast levels", "Upcast levels"]
            .iter()
            .map(|s| s.to_string())
            .collect(),
        rows: by_case,
    }];

    let mut largest: Vec<&Vec<String>> = pt.rows.iter().filter(|r| num(r, "n_dropped") > 0).collect();
    largest.sort_by(|a, b| {
        num(b, "n_dropped")
            .cmp(&num(a, "n_dropped"))
            .then_with(|| cell(a, "filename").cmp(&cell(b, "filename")))
            .then_with(|| cell(a, "profile_timestamp").cmp(&cell(b, "profile_timestamp")))
    });
    let body: Vec<Vec<String>> = largest
        .iter()
        .take(UPCAST_TOP)
        .map(|r| {
            vec![
                cell(r, "filename"),
                cell(r, "profile_no").replace(',', ", "),
                cell(r, "profile_no_dropped").replace(',', ", "),
                cell(r, "profile_timestamp"),
                cell(r, "case").replace('_', " "),
                fmt_int(num(r, "n_kept")),
                fmt_int(num(r, "n_dropped")),
                fmt_pres_range(&cell(r, "pres_min_kept"), &cell(r, "pres_max_kept")),
            ]
        })
        .collect();
    if !body.is_empty() {
        tables.push(Table {
            title: Some("Largest casts".into()),
            desc: DESC_UPCAST_LARGEST.into(),
            headers: ["File", "Records", "Upcast records", "Time", "Case", "Downcast levels", "Upcast levels", "Downcast pressure (dbar)"]
                .iter()
                .map(|s| s.to_string())
                .collect(),
            rows: body,
        });
    }
    tables
}

fn parent_section(title: &str, desc: &str) -> Section {
    Section { level: 1, title: title.into(), desc: desc.into(), files: vec![], tables: vec![] }
}

/// File-coverage summary from the header YAML report (one row per source file).
fn file_summary_section(t: &Tsv, path: String) -> Section {
    let n_files = t.rows.len() as u64;
    let mut rows = vec![vec!["Files".into(), fmt_int(n_files), String::new()]];
    for (label, colname) in [
        ("with TEMP", "has_temp"),
        ("with PSAL", "has_psal"),
        ("with PRES", "has_pres"),
        ("with DEPH", "has_deph"),
        ("with TIME_QC", "has_time_qc"),
        ("with POSITION_QC", "has_position_qc"),
    ] {
        let n = t.count_eq(colname, "true");
        rows.push(vec![label.into(), fmt_int(n), fmt_pct(pct(n, n_files))]);
    }

    // Distinct extra (non-core) parameters across all files.
    let mut extras: HashSet<String> = HashSet::new();
    if let Some(i) = t.col("extra_params") {
        for r in &t.rows {
            if let Some(cell) = r.get(i) {
                for p in cell.split(';').map(str::trim).filter(|s| !s.is_empty()) {
                    extras.insert(p.to_string());
                }
            }
        }
    }
    let mut extra_list: Vec<String> = extras.into_iter().collect();
    extra_list.sort();
    rows.push(vec![
        "Extra parameters".into(),
        if extra_list.is_empty() { "none".into() } else { extra_list.join(", ") },
        String::new(),
    ]);

    Section {
        level: 1,
        title: "File summary".into(),
        desc: DESC_FILES.into(),
        files: vec![path],
        tables: vec![Table {
            title: None,
            desc: String::new(),
            headers: vec!["Metric".into(), "Count".into(), "% of files".into()],
            rows,
        }],
    }
}

/// Mark-duplicates section: current counts + the duplicate profiles that would be
/// removed, plus the within-/across-platform split and the group-size distribution
/// from the `.dups.tsv`.
fn markdup_section(
    p: &StemPaths,
    baseline: Option<Counts>,
    cleaned: Option<Counts>,
) -> Result<Section, Box<dyn Error>> {
    let t = Tsv::read(&p.markdup)?;
    let c = Counts::from_platform_tsv(&t);
    let dup_profiles = t.sum_u64("dup_profiles");

    let mut files = vec![path_str(&p.markdup)];
    let mut tables = Vec::new();

    // Main table: counts vs original (and vs cleaned), plus the duplicate profiles
    // that the next stage would thin out. The extra row follows the same column
    // meanings — a count and its share of the original / cleaned profiles — but
    // leaves the "Deleted" cells blank, since this stage removes nothing.
    let mut main = stage_table(c, baseline, cleaned);
    let base_profiles = baseline.unwrap_or(c).profiles;
    let mut extra = vec![
        "Duplicate profiles".into(),
        fmt_int(dup_profiles),
        fmt_pct(pct(dup_profiles, base_profiles)),
        String::new(),
    ];
    if let Some(cl) = cleaned {
        extra.extend([
            fmt_int(cl.profiles),
            fmt_pct(pct(dup_profiles, cl.profiles)),
            String::new(),
        ]);
    }
    main.rows.push(extra);
    tables.push(main);

    // Within-/across-platform split and group sizes, from the .dups.tsv.
    if p.dups.exists() {
        files.push(path_str(&p.dups));
        let dups = Tsv::read(&p.dups)?;
        let groups = dup_groups(&dups);
        let (within, across) = dup_split(&groups);
        let total_profiles = within.profiles + across.profiles;
        let total_obs = within.obs + across.obs;
        tables.push(dup_table(
            "Duplicates within a platform",
            DESC_DUPS_WITHIN,
            &within,
            total_profiles,
            total_obs,
        ));
        tables.push(dup_table(
            "Duplicates across platforms",
            DESC_DUPS_ACROSS,
            &across,
            total_profiles,
            total_obs,
        ));
        tables.push(group_size_table(&groups, total_profiles));
    }

    Ok(Section {
        level: 2,
        title: "Mark duplicates".into(),
        desc: DESC_MARKDUP.into(),
        files,
        tables,
    })
}

/// How many profiles each duplicate group holds. Sizes above `GROUP_SIZE_CAP`
/// collapse into a single trailing `<cap+1>+` row.
fn group_size_table(groups: &[DupGroup], total_profiles: u64) -> Table {
    // BTreeMap keeps the sizes ascending; the cap maps every larger group to one bin.
    let mut bins: BTreeMap<u64, (u64, u64)> = BTreeMap::new(); // size → (groups, profiles)
    for g in groups {
        let e = bins.entry(g.profiles.min(GROUP_SIZE_CAP + 1)).or_default();
        e.0 += 1;
        e.1 += g.profiles;
    }

    let rows = bins
        .iter()
        .map(|(size, (n_groups, n_profiles))| {
            let label = if *size > GROUP_SIZE_CAP {
                format!("{}+", GROUP_SIZE_CAP + 1)
            } else {
                size.to_string()
            };
            vec![
                label,
                fmt_int(*n_groups),
                fmt_int(*n_profiles),
                fmt_pct(pct(*n_profiles, total_profiles)),
            ]
        })
        .collect();

    Table {
        title: Some("Duplicate group sizes".into()),
        desc: DESC_GROUP_SIZES.into(),
        headers: vec![
            "Profiles per group".into(),
            "Groups".into(),
            "Profiles".into(),
            "% of duplicates".into(),
        ],
        rows,
    }
}

#[derive(Default)]
struct DupStats {
    groups: u64,
    profiles: u64,
    obs: u64,
    platforms: HashSet<String>,
}

/// One `dup_group` of the `.dups.tsv`, aggregated.
#[derive(Default)]
struct DupGroup {
    platforms: HashSet<String>,
    profiles: u64,
    obs: u64,
}

/// Aggregate the `.dups.tsv` rows (one per duplicate profile) into their groups.
fn dup_groups(t: &Tsv) -> Vec<DupGroup> {
    let gi = t.col("dup_group");
    let pi = t.col("platform_code");
    let oi = t.col("n_obs");

    let mut groups: HashMap<String, DupGroup> = HashMap::new();
    for r in &t.rows {
        let g = gi.and_then(|i| r.get(i)).cloned().unwrap_or_default();
        let plat = pi.and_then(|i| r.get(i)).cloned().unwrap_or_default();
        let obs = oi.map(|i| parse_u64(r.get(i))).unwrap_or(0);
        let e = groups.entry(g).or_default();
        e.platforms.insert(plat);
        e.profiles += 1;
        e.obs += obs;
    }
    groups.into_values().collect()
}

/// Split the duplicate groups into within-platform (a group confined to a single
/// platform) and across-platform (spanning two or more).
fn dup_split(groups: &[DupGroup]) -> (DupStats, DupStats) {
    let mut within = DupStats::default();
    let mut across = DupStats::default();
    for g in groups {
        let target = if g.platforms.len() <= 1 { &mut within } else { &mut across };
        target.groups += 1;
        target.profiles += g.profiles;
        target.obs += g.obs;
        target.platforms.extend(g.platforms.iter().cloned());
    }
    (within, across)
}

fn dup_table(title: &str, desc: &str, s: &DupStats, total_profiles: u64, total_obs: u64) -> Table {
    Table {
        title: Some(title.into()),
        desc: desc.into(),
        headers: vec!["Metric".into(), "Count".into(), "% of duplicates".into()],
        rows: vec![
            vec!["Duplicate groups".into(), fmt_int(s.groups), String::new()],
            vec![
                "Duplicate profiles".into(),
                fmt_int(s.profiles),
                fmt_pct(pct(s.profiles, total_profiles)),
            ],
            vec!["Platforms".into(), fmt_int(s.platforms.len() as u64), String::new()],
            vec!["Observations".into(), fmt_int(s.obs), fmt_pct(pct(s.obs, total_obs))],
        ],
    }
}

// ── Count tables ──────────────────────────────────────────────────────────────

/// A plain platforms/profiles/observations table (used for the Conversion baseline).
fn counts_table(c: Counts) -> Table {
    Table {
        title: None,
        desc: String::new(),
        headers: vec!["Metric".into(), "Count".into()],
        rows: vec![
            vec!["Platforms".into(), fmt_int(c.platforms)],
            vec!["Profiles".into(), fmt_int(c.profiles)],
            vec!["Observations".into(), fmt_int(c.obs)],
        ],
    }
}

/// Observations per data-mode code (R/A/D, and unknown) for each parameter,
/// summed over the per-platform `<param>_dm_<code>` columns. A parameter appears
/// only when its columns are present; `None` when none are (a report of a file
/// converted before the data-mode columns existed). The Unknown columns appear
/// only when the report has `<param>_dm_unknown` counts (reports made before
/// that count existed lack them).
fn data_mode_table(t: &Tsv, total_obs: u64) -> Option<Table> {
    let params: Vec<(&str, &str)> = [("Temperature", "temp"), ("Salinity", "psal"), ("Pressure", "pres")]
        .into_iter()
        .filter(|(_, m)| t.col(&format!("{m}_dm_r")).is_some())
        .collect();
    if params.is_empty() {
        return None;
    }
    let has_unknown = params.iter().any(|(_, m)| t.col(&format!("{m}_dm_unknown")).is_some());
    let mut codes = vec!["r", "a", "d"];
    let mut headers = vec!["Parameter", "Real-time (R)", "% R", "Adjusted (A)", "% A", "Delayed mode (D)", "% D"];
    if has_unknown {
        codes.push("unknown");
        headers.extend(["Unknown", "% Unknown"]);
    }
    let rows = params
        .iter()
        .map(|(label, m)| {
            let mut r = vec![(*label).to_string()];
            for code in &codes {
                let n = t.sum_u64(&format!("{m}_dm_{code}"));
                r.extend([fmt_int(n), fmt_pct(pct(n, total_obs))]);
            }
            r
        })
        .collect();
    Some(Table {
        title: Some("Data mode".into()),
        desc: DESC_DATA_MODE.into(),
        headers: headers.iter().map(|s| s.to_string()).collect(),
        rows,
    })
}

/// Longitude / latitude extremes of the filtered data, next to the pre-filter
/// extremes when those are available.
fn bbox_table(kept: BBox, original: Option<BBox>) -> Table {
    let mut headers = vec!["Metric".to_string(), "Filtered".to_string()];
    if original.is_some() {
        headers.push("Original".to_string());
    }

    let fields: [BBoxField; 4] = [
        ("Longitude min", |b| b.lon_min),
        ("Longitude max", |b| b.lon_max),
        ("Latitude min", |b| b.lat_min),
        ("Latitude max", |b| b.lat_max),
    ];

    let rows = fields
        .iter()
    .map(|(label, get)| {
        let mut r = vec![(*label).to_string(), fmt_deg(get(&kept))];
        if let Some(o) = original {
            r.push(fmt_deg(get(&o)));
        }
        r
    })
    .collect();

    Table { title: Some("Bounding box".into()), desc: DESC_BBOX.into(), headers, rows }
}

/// A stage table with "% of original" / "Deleted" columns relative to `baseline`.
///
/// When `cleaned` is given, three more columns compare the stage against the
/// cleaned data it actually ran on: the cleaned count, the stage's share of it,
/// and how much of it the stage deleted.
fn stage_table(c: Counts, baseline: Option<Counts>, cleaned: Option<Counts>) -> Table {
    let b = baseline.unwrap_or(c);

    let mut headers: Vec<String> =
        ["Metric", "Count", "% of original", "Deleted"].iter().map(|s| s.to_string()).collect();
    if cleaned.is_some() {
        headers.extend(
            ["Cleaned", "% of cleaned", "Deleted (cleaned)"].iter().map(|s| s.to_string()),
        );
    }

    let row = |name: &str, n: u64, base: u64, clean_base: Option<u64>| {
        let p = pct(n, base);
        let mut r = vec![name.into(), fmt_int(n), fmt_pct(p), fmt_pct(deleted(p))];
        if let Some(cb) = clean_base {
            let q = pct(n, cb);
            r.extend([fmt_int(cb), fmt_pct(q), fmt_pct(deleted(q))]);
        }
        r
    };

    Table {
        title: None,
        desc: String::new(),
        headers,
        rows: vec![
            row("Platforms", c.platforms, b.platforms, cleaned.map(|x| x.platforms)),
            row("Profiles", c.profiles, b.profiles, cleaned.map(|x| x.profiles)),
            row("Observations", c.obs, b.obs, cleaned.map(|x| x.obs)),
        ],
    }
}

// ── Formatting helpers ────────────────────────────────────────────────────────

pub(super) fn pct(n: u64, base: u64) -> f64 {
    if base == 0 {
        f64::NAN
    } else {
        100.0 * n as f64 / base as f64
    }
}

fn deleted(pct_of_original: f64) -> f64 {
    if pct_of_original.is_nan() {
        f64::NAN
    } else {
        100.0 - pct_of_original
    }
}

pub(super) fn fmt_pct(v: f64) -> String {
    if v.is_nan() {
        String::new()
    } else {
        format!("{v:.1}%")
    }
}

/// Decimal degrees to 3 places (about 100 m); an unknown extreme renders empty.
fn fmt_deg(v: Option<f64>) -> String {
    match v {
        Some(v) if !v.is_nan() => format!("{v:.3}"),
        _ => String::new(),
    }
}

/// A kept pressure range, `min to max` in dbar, to 2 decimals without trailing
/// zeros: pressures derived from depth are stored as `f32`, and `1.9999965 to
/// 3522.0022` reads better as `2 to 3522`. A value that does not parse is kept.
pub(super) fn fmt_pres_range(min: &str, max: &str) -> String {
    let f = |s: &str| match s.trim().parse::<f64>() {
        Ok(v) if v.is_finite() => {
            let t = format!("{v:.2}");
            let t = t.trim_end_matches('0').trim_end_matches('.');
            if t == "-0" { "0".to_string() } else { t.to_string() }
        }
        _ => s.trim().to_string(),
    };
    format!("{} to {}", f(min), f(max))
}

/// Integer with thousands separators, e.g. `12345` → `12,345`.
pub(super) fn fmt_int(n: u64) -> String {
    let digits = n.to_string();
    let bytes = digits.as_bytes();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (i, b) in bytes.iter().enumerate() {
        if i > 0 && (bytes.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(*b as char);
    }
    out
}

pub(super) fn path_str(p: &Path) -> String {
    p.to_string_lossy().replace('\\', "/")
}

// ── Renderers ─────────────────────────────────────────────────────────────────

pub(super) fn render_md(title: &str, notes: &[String], sections: &[Section]) -> String {
    let mut s = String::new();
    s.push_str(&format!("# {title}\n\n"));
    for n in notes {
        s.push_str(&format!("> {n}\n\n"));
    }
    if sections.is_empty() {
        s.push_str("_No section source files were found._\n");
        return s;
    }
    for sec in sections {
        let hashes = "#".repeat(sec.level as usize + 1); // page title is `#`
        s.push_str(&format!("{hashes} {}\n\n", sec.title));
        if !sec.desc.is_empty() {
            s.push_str(&format!("{}\n\n", sec.desc));
        }
        for f in &sec.files {
            s.push_str(&format!("- File: `{f}`\n"));
        }
        if !sec.files.is_empty() {
            s.push('\n');
        }
        for t in &sec.tables {
            if let Some(title) = &t.title {
                s.push_str(&format!("**{title}**\n\n"));
            }
            if !t.desc.is_empty() {
                s.push_str(&format!("{}\n\n", t.desc));
            }
            s.push_str(&format!("| {} |\n", t.headers.join(" | ")));
            s.push_str(&format!("|{}|\n", t.headers.iter().map(|_| " --- ").collect::<Vec<_>>().join("|")));
            for row in &t.rows {
                s.push_str(&format!("| {} |\n", row.join(" | ")));
            }
            s.push('\n');
        }
    }
    s
}

pub(super) fn render_html(title: &str, notes: &[String], sections: &[Section]) -> String {
    let mut b = String::new();
    b.push_str("<!DOCTYPE html>\n<html lang=\"en\">\n<head>\n<meta charset=\"utf-8\">\n");
    b.push_str(&format!("<title>{}</title>\n", esc(title)));
    b.push_str("<style>\n");
    b.push_str(
        "body{font-family:system-ui,-apple-system,Segoe UI,Roboto,sans-serif;\
         max-width:60rem;margin:2rem auto;padding:0 1rem;color:#1a1a1a;line-height:1.5}\n\
         h1{border-bottom:2px solid #ccc;padding-bottom:.2em}\n\
         h2{margin-top:2rem;border-bottom:1px solid #e0e0e0;padding-bottom:.2em}\n\
         table{border-collapse:collapse;margin:.5rem 0 1.5rem}\n\
         th,td{border:1px solid #ccc;padding:.35rem .7rem;text-align:left}\n\
         th{background:#f2f2f2}\n\
         td:nth-child(n+2){text-align:right;font-variant-numeric:tabular-nums}\n\
         .files{color:#555;font-size:.9em;list-style:none;padding-left:0}\n\
         .files code{background:#f5f5f5;padding:.1em .3em;border-radius:3px}\n\
         .tabletitle{font-weight:600;margin:.5rem 0 .2rem}\n\
         .desc{margin:.5rem 0;max-width:48rem}\n\
         .note{border-left:4px solid #b0c4de;background:#f7fafd;margin:.6rem 0;\
         padding:.5rem .9rem}\n",
    );
    b.push_str("</style>\n</head>\n<body>\n");
    b.push_str(&format!("<h1>{}</h1>\n", esc(title)));
    for n in notes {
        b.push_str(&format!("<p class=\"note\">{}</p>\n", esc(n)));
    }

    if sections.is_empty() {
        b.push_str("<p><em>No section source files were found.</em></p>\n");
    }
    for sec in sections {
        // Shift one level below the page's <h1> title, mirroring the Markdown
        // renderer (page `#`, level-1 section `##`, level-2 `###`).
        let tag = format!("h{}", sec.level + 1);
        b.push_str(&format!("<{tag}>{}</{tag}>\n", esc(&sec.title)));
        if !sec.desc.is_empty() {
            b.push_str(&format!("<p class=\"desc\">{}</p>\n", esc(&sec.desc)));
        }
        if !sec.files.is_empty() {
            b.push_str("<ul class=\"files\">\n");
            for f in &sec.files {
                b.push_str(&format!("<li>File: <code>{}</code></li>\n", esc(f)));
            }
            b.push_str("</ul>\n");
        }
        for t in &sec.tables {
            if let Some(title) = &t.title {
                b.push_str(&format!("<p class=\"tabletitle\">{}</p>\n", esc(title)));
            }
            if !t.desc.is_empty() {
                b.push_str(&format!("<p class=\"desc\">{}</p>\n", esc(&t.desc)));
            }
            b.push_str("<table>\n<thead><tr>");
            for h in &t.headers {
                b.push_str(&format!("<th>{}</th>", esc(h)));
            }
            b.push_str("</tr></thead>\n<tbody>\n");
            for row in &t.rows {
                b.push_str("<tr>");
                for cell in row {
                    b.push_str(&format!("<td>{}</td>", esc(cell)));
                }
                b.push_str("</tr>\n");
            }
            b.push_str("</tbody>\n</table>\n");
        }
    }
    b.push_str("</body>\n</html>\n");
    b
}

fn esc(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

#[cfg(test)]
mod tests {
    use super::fmt_pres_range;

    #[test]
    fn pressure_ranges_drop_float_noise() {
        assert_eq!(fmt_pres_range("1.9999965", "3522.0022"), "2 to 3522");
        assert_eq!(fmt_pres_range("2.03", "277.36"), "2.03 to 277.36");
        assert_eq!(fmt_pres_range("5.4", "330.9"), "5.4 to 330.9");
        assert_eq!(fmt_pres_range("0.001", ""), "0 to ");
    }
}
