//! `report upcast`: one page on the full down-and-up casts of every product.
//!
//! Reads, for every stem given:
//!
//! - `<report_dir>/clean/markpass/<stem>.casts.summary.tsv`, written by
//!   `markpass --report`: the casts in the cleaned data (inside the region box,
//!   after QC), with `<stem>.summary.tsv` there saying whether their upcasts
//!   were kept apart or dropped (a 0.38 to 0.40 tree has
//!   `clean/droppres/<stem>.summary.tsv`: dropped);
//! - under `<report_dir>/convert/upcast/`, written by `markpres --upcast-report`
//!   over whole files: `<stem>.summary.tsv` for the settings, `<stem>.profiles.tsv`
//!   for the casts to check, and `sweep/L<levels>_R<rise>_D<dbar>/<stem>.summary.tsv`,
//!   the same summaries at other settings (written by `convert_data.sh sweep`),
//!   when present;
//! - `<stem>.direction.tsv` there, also from `markpres`: every record by its
//!   direction mark against its stored order, when present;
//! - a list of casts to check (`check.tsv` there, or `--check`), when present:
//!   columns `filename` and `profile_no`, and optionally `stem` (limit the lookup
//!   to one product) and `expected` (free text shown beside the result).
//!
//! Sections whose files are absent are left out. The page uses the same Markdown
//! and HTML renderers as `report summary`.

use std::collections::HashMap;
use std::error::Error;
use std::fs::File;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use super::summary::{
    disagree, fmt_int, fmt_pres_range, fmt_share, parse_u64, path_str, render_html, render_md, Directions, Section,
    Table, Tsv, MARKS,
};
use crate::cli::SummaryFormat;

/// Everything [`run`] needs.
pub struct Opts<'a> {
    pub report_dir: &'a Path,
    pub format: SummaryFormat,
    /// Page title; defaults to `Full casts`.
    pub title: Option<&'a str>,
    /// `(stem, label)` for each product, in page order.
    pub stems: &'a [(String, String)],
    /// The casts to check; defaults to `<report_dir>/convert/upcast/check.tsv`.
    pub check: Option<&'a Path>,
    pub output: Option<&'a Path>,
}

const DESC_PRODUCTS: &str = "Full CTD casts in the cleaned data of every product: found in the \
    source order of each file before the merge sorted it by pressure (`markpres`), and counted after \
    the QC and region filters (`markpass`), so the counts are those of the data that is kept. The \
    upcast is kept apart from the downcast, as a profile of its own, or dropped when the pipeline asks \
    for it: the levels after the deepest one for a cast in one record, the upcast records for a cast \
    split over records of the same file, platform, time and position, and the A records of a cast \
    whose records the pressures cannot tell apart but the direction marks can. Groups of upcast \
    records only are kept as upcasts, and a cast is kept whole (and marked mixed) when one of its \
    passes would be left without the temperature or salinity the other has. Each product's own page \
    breaks these down further.";

const DESC_SWEEP: &str = "The counts over whole files, before the region and QC filters, at the \
    defaults and with one setting changed at a time. \
    \"Levels\" is the fewest levels a pass needs (`--min-upcast-levels`), \"Rise\" the smallest share of \
    the record's pressure range it must span (`--min-upcast-rise`), and \"Floor\" the smallest rise in \
    dbar (`--min-upcast-dbar`). The pairs of a downcast and an upcast record are clear cut, so the \
    split count should barely move; the count of full casts in one record should change little \
    between neighbouring settings. The records whose outcome changes are plotted on the Full casts: \
    records that change page.";

const DESC_CHECK: &str = "Casts picked for checking by hand, with what `markpres` decided for them \
    over whole files, at the settings of the product table. A record not in a product's upcast list \
    was not handled: it is sorted as before.";

/// One sweep setting: levels, rise, floor (dbar).
pub(super) type Setting = (u64, f64, f64);

/// ctddump's default setting.
pub(super) const DEFAULT_SETTING: Setting =
    (crate::upcast::DEFAULT_MIN_LEVELS as u64, crate::upcast::DEFAULT_MIN_RISE, crate::upcast::DEFAULT_MIN_DBAR);

/// Which single setting differs from the default: `default`, `levels`, `rise`,
/// `floor`, or `several`.
pub(super) fn changed(s: &Setting) -> &'static str {
    let d = DEFAULT_SETTING;
    match (s.0 != d.0, s.1 != d.1, s.2 != d.2) {
        (false, false, false) => "default",
        (true, false, false) => "levels",
        (false, true, false) => "rise",
        (false, false, true) => "floor",
        _ => "several",
    }
}

/// Order: the default, then levels, rise and floor changes, each by value.
pub(super) fn setting_order(a: &Setting, b: &Setting) -> std::cmp::Ordering {
    let rank = |s: &Setting| ["default", "levels", "rise", "floor", "several"].iter().position(|c| *c == changed(s)).unwrap();
    rank(a)
        .cmp(&rank(b))
        .then(a.0.cmp(&b.0))
        .then(a.1.total_cmp(&b.1))
        .then(a.2.total_cmp(&b.2))
}

/// Trim a float for display: `0.5`, `5`, `2.5`.
pub(super) fn fmt_num(v: f64) -> String {
    let s = format!("{v}");
    s.strip_suffix(".0").map(str::to_string).unwrap_or(s)
}

fn upcast_dir(report_dir: &Path) -> PathBuf {
    report_dir.join("convert/upcast")
}

fn strs(v: &[&str]) -> Vec<String> {
    v.iter().map(|s| s.to_string()).collect()
}

/// The first data row's value of `name`, or "".
fn first(t: &Tsv, name: &str) -> String {
    t.col(name).and_then(|i| t.rows.first().and_then(|r| r.get(i))).cloned().unwrap_or_default()
}

/// Write the page to `o.output` (or stdout).
pub fn run(o: Opts) -> Result<(), Box<dyn Error>> {
    let dir = upcast_dir(o.report_dir);
    let mut sections = Vec::new();
    sections.extend(products_section(o.report_dir, &dir, o.stems)?);
    sections.extend(direction_section(&dir, o.stems)?);
    sections.extend(sweep_section(&dir, o.stems)?);
    let default_check = dir.join("check.tsv");
    let check = o.check.map(Path::to_path_buf).or_else(|| default_check.exists().then_some(default_check));
    if let Some(c) = check {
        sections.push(check_section(&dir, o.stems, &c)?);
    }

    let title = o.title.unwrap_or("Full casts");
    let page = match o.format {
        SummaryFormat::Md => render_md(title, &[], &sections),
        SummaryFormat::Html => render_html(title, &[], &sections),
    };
    let mut w: Box<dyn Write> = match o.output {
        Some(p) => Box::new(File::create(p).map_err(|e| format!("Cannot create {}: {}", p.display(), e))?),
        None => Box::new(io::stdout().lock()),
    };
    w.write_all(page.as_bytes())?;
    w.flush()?;
    Ok(())
}

/// Counts of one upcast summary TSV, in table order.
const COUNT_COLS: [&str; 8] = [
    "n_one_record", "n_split_records", "n_up_only", "n_kept_whole", "n_records_dropped", "n_levels_dropped",
    "n_platforms", "n_files",
];
/// The counts that sum across products (all but platforms and files).
const N_SUMMED: usize = 6;

/// The counts from markpass's cast summaries (or droppres's, 0.38 to 0.40),
/// the settings from markpres's (`mark_dir`).
fn products_section(
    report_dir: &Path,
    mark_dir: &Path,
    stems: &[(String, String)],
) -> Result<Option<Section>, Box<dyn Error>> {
    let mut rows = Vec::new();
    let mut files = Vec::new();
    let mut totals = [0u64; COUNT_COLS.len()];
    let mut settings = std::collections::BTreeSet::new();
    for (stem, label) in stems {
        let new = report_dir.join("clean/markpass").join(format!("{stem}.casts.summary.tsv"));
        let old = report_dir.join("clean/droppres").join(format!("{stem}.summary.tsv"));
        let path = if new.exists() { new } else { old };
        if !path.exists() {
            continue;
        }
        // What markpass did with the upcasts (none said: dropped, as droppres).
        let marks = report_dir.join("clean/markpass").join(format!("{stem}.summary.tsv"));
        let action = if marks.exists() { first(&Tsv::read(&marks)?, "upcast") } else { "drop".to_string() };
        let t = Tsv::read(&path)?;
        let marked = mark_dir.join(format!("{stem}.summary.tsv"));
        let m = if marked.exists() { Some(Tsv::read(&marked)?) } else { None };
        let mset = |name: &str| m.as_ref().map(|m| first(m, name)).unwrap_or_default();
        let mode = mset("upcast");
        settings.insert((mode.clone(), mset("min_upcast_levels"), mset("min_upcast_rise"), mset("min_upcast_dbar")));
        let done = match (mode.as_str(), action.as_str()) {
            ("keep", _) => "not looked for",
            (_, "keep") => "kept apart",
            _ => "dropped",
        };
        let mut row = vec![label.clone(), done.to_string()];
        for (i, c) in COUNT_COLS.iter().enumerate() {
            let n = t.sum_u64(c);
            totals[i] += n;
            row.push(fmt_int(n));
        }
        rows.push(row);
        files.push(path_str(&path));
    }
    if rows.is_empty() {
        return Ok(None);
    }
    if rows.len() > 1 {
        let mut row = vec!["All products".to_string(), String::new()];
        // Platforms and files can repeat across products, so they are not summed.
        for (i, n) in totals.iter().enumerate() {
            row.push(if i >= N_SUMMED { String::new() } else { fmt_int(*n) });
        }
        rows.push(row);
    }
    let setting = if settings.len() == 1 {
        let (mode, l, r, d) = settings.iter().next().unwrap();
        if mode.is_empty() {
            "Settings: not known (no markpres summary under convert/upcast/).".to_string()
        } else if mode == "keep" {
            "Settings: casts not looked for (`markpres --upcast keep`).".to_string()
        } else {
            format!(
                "Settings: at least {l} levels per pass, rising at least {r} of the record's pressure range \
                 and at least {d} dbar."
            )
        }
    } else {
        "The products were marked with different settings; see each product's markpres summary TSV.".to_string()
    };
    Ok(Some(Section {
        level: 1,
        title: "By product".into(),
        desc: DESC_PRODUCTS.into(),
        files,
        tables: vec![Table {
            title: None,
            desc: setting,
            headers: strs(&[
                "Product",
                "Upcasts",
                "In one record",
                "Split",
                "Upcast only",
                "Kept whole",
                "Upcast records",
                "Upcast levels",
                "Platforms",
                "Files",
            ]),
            rows,
        }],
    }))
}

const DESC_DIRECTION: &str = "The direction mark of every source record (`DIRECTION`: A ascending, \
    D descending, U unknown), over whole files before the QC and region filters. A mark disagrees \
    with the stored pressures when an A record is stored going down (its last pressure deeper than \
    its first) or a D record going up. The pressures decide which records form a cast's upcast; the \
    marks decide only where the pressures cannot, splitting a group of D and A records stored the \
    same way. Products that share source files (the global NRT files feed \
    every region they visit) count those records in each, so the rows are not summed.";

/// One row per product with a `direction.tsv`: records by mark, and the marks
/// that disagree with the stored order.
fn direction_section(dir: &Path, stems: &[(String, String)]) -> Result<Option<Section>, Box<dyn Error>> {
    let mut rows = Vec::new();
    let mut files = Vec::new();
    for (stem, label) in stems {
        let path = dir.join(format!("{stem}.direction.tsv"));
        if !path.exists() {
            continue;
        }
        let d = Directions::read(&path)?;
        let mut row = vec![label.clone(), fmt_int(d.records())];
        row.extend(MARKS.iter().map(|(m, _)| fmt_int(d.of(m).total())));
        for m in ["A", "D"] {
            let s = d.of(m);
            let n = disagree(m, &s).unwrap_or(0);
            row.push(fmt_int(n));
            row.push(if s.total() > 0 { fmt_share(n, s.total()) } else { String::new() });
        }
        rows.push(row);
        files.push(path_str(&path));
    }
    if rows.is_empty() {
        return Ok(None);
    }
    Ok(Some(Section {
        level: 1,
        title: "Direction marks".into(),
        desc: DESC_DIRECTION.into(),
        files,
        tables: vec![Table {
            title: None,
            desc: String::new(),
            headers: strs(&[
                "Product",
                "Records",
                "A",
                "D",
                "U",
                "Fill",
                "No variable",
                "A stored down",
                "% of A",
                "D stored up",
                "% of D",
            ]),
            rows,
        }],
    }))
}

/// `L<levels>_R<rise>_D<dbar>` sub-directories of `sweep/`, default first, then
/// one change at a time.
pub(super) fn sweep_settings(dir: &Path) -> Vec<(Setting, PathBuf)> {
    let Ok(entries) = std::fs::read_dir(dir.join("sweep")) else { return Vec::new() };
    let mut out: Vec<(Setting, PathBuf)> = entries
        .filter_map(|e| e.ok())
        .filter(|e| e.path().is_dir())
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().to_string();
            let (l, rest) = name.strip_prefix('L')?.split_once("_R")?;
            let (r, d) = rest.split_once("_D")?;
            Some(((l.parse().ok()?, r.parse().ok()?, d.parse().ok()?), e.path()))
        })
        .collect();
    out.sort_by(|a, b| setting_order(&a.0, &b.0));
    out
}

fn sweep_section(dir: &Path, stems: &[(String, String)]) -> Result<Option<Section>, Box<dyn Error>> {
    let settings = sweep_settings(dir);
    if settings.is_empty() {
        return Ok(None);
    }
    let mut tables = Vec::new();
    for (stem, label) in stems {
        let mut rows = Vec::new();
        let mut splits: Vec<(Setting, u64)> = Vec::new();
        for (st, path) in &settings {
            let f = path.join(format!("{stem}.summary.tsv"));
            if !f.exists() {
                continue;
            }
            let t = Tsv::read(&f)?;
            let mut row = vec![
                changed(st).to_string(),
                st.0.to_string(),
                fmt_num(st.1),
                fmt_num(st.2),
            ];
            for c in &COUNT_COLS[..N_SUMMED] {
                row.push(fmt_int(t.sum_u64(c)));
            }
            splits.push((*st, t.sum_u64("n_split_records")));
            rows.push(row);
        }
        if rows.is_empty() {
            continue;
        }
        // How far the split count moves across the settings.
        let desc = match (splits.iter().find(|(s, _)| changed(s) == "default"), splits.iter().map(|s| s.1).min(), splits.iter().map(|s| s.1).max()) {
            (Some((_, d)), Some(lo), Some(hi)) if *d > 0 => format!(
                "Split casts range from {} to {} over these settings, {:.1}% around the default {}.",
                fmt_int(lo),
                fmt_int(hi),
                100.0 * (hi - lo) as f64 / *d as f64,
                fmt_int(*d)
            ),
            _ => String::new(),
        };
        tables.push(Table {
            title: Some(label.clone()),
            desc,
            headers: strs(&[
                "Changed",
                "Levels",
                "Rise",
                "Floor (dbar)",
                "In one record",
                "Split",
                "Upcast only",
                "Kept whole",
                "Upcast records",
                "Upcast levels",
            ]),
            rows,
        });
    }
    if tables.is_empty() {
        return Ok(None);
    }
    Ok(Some(Section {
        level: 1,
        title: "Settings".into(),
        desc: DESC_SWEEP.into(),
        files: vec![path_str(&dir.join("sweep"))],
        tables,
    }))
}

/// The outcome `markpres` gave one record, from the product's measures
/// (read once per product and kept in `cache`), or `None` when there are no
/// measures or the record is not in them.
fn record_outcome(
    dir: &Path,
    stem: &str,
    cache: &mut HashMap<String, Option<Tsv>>,
    file: &str,
    record: &str,
) -> Result<Option<String>, Box<dyn Error>> {
    if !cache.contains_key(stem) {
        let path = dir.join(format!("{stem}.measures.tsv"));
        let t = if path.exists() { Some(Tsv::read(&path)?) } else { None };
        cache.insert(stem.to_string(), t);
    }
    let Some(t) = cache.get(stem).and_then(Option::as_ref) else {
        return Ok(None);
    };
    let (Some(fi), Some(pi), Some(oi)) = (t.col("filename"), t.col("profile_no"), t.col("outcome")) else {
        return Ok(None);
    };
    Ok(t.rows
        .iter()
        .find(|r| r.get(fi).map(String::as_str) == Some(file) && r.get(pi).map(String::as_str) == Some(record))
        .and_then(|r| r.get(oi).cloned()))
}

fn check_section(dir: &Path, stems: &[(String, String)], check: &Path) -> Result<Section, Box<dyn Error>> {
    let ct = Tsv::read(check)?;
    let ccell = |r: &[String], name: &str| ct.col(name).and_then(|i| r.get(i)).map(|s| s.trim().to_string()).unwrap_or_default();
    // Each product's profiles list, read once.
    let mut lists: Vec<(&str, &str, Tsv)> = Vec::new();
    for (stem, label) in stems {
        let path = dir.join(format!("{stem}.profiles.tsv"));
        if path.exists() {
            lists.push((stem, label, Tsv::read(&path)?));
        }
    }

    let mut measures: HashMap<String, Option<Tsv>> = HashMap::new();
    let mut rows = Vec::new();
    for c in &ct.rows {
        let (file, record, want, only) =
            (ccell(c, "filename"), ccell(c, "profile_no"), ccell(c, "expected"), ccell(c, "stem"));
        let mut found = false;
        for (stem, label, pt) in &lists {
            if !only.is_empty() && only != *stem {
                continue;
            }
            let cell = |r: &[String], name: &str| pt.col(name).and_then(|i| r.get(i)).cloned().unwrap_or_default();
            let num = |r: &[String], name: &str| pt.col(name).map(|i| parse_u64(r.get(i))).unwrap_or(0);
            for r in &pt.rows {
                if cell(r, "filename") != file || !cell(r, "profile_no").split(',').any(|n| n == record) {
                    continue;
                }
                found = true;
                let dropped = cell(r, "profile_no_dropped");
                let result = match cell(r, "case").as_str() {
                    "split_records" if dropped.split(',').any(|n| n == record) => {
                        format!("split cast: this record dropped (records {})", cell(r, "profile_no").replace(',', ", "))
                    }
                    "split_records" => {
                        // A kept record of a split cast may itself be a full
                        // cast, trimmed at its deepest level (the measures say).
                        let trimmed = record_outcome(dir, stem, &mut measures, &file, &record)?.as_deref() == Some("trimmed");
                        format!(
                            "split cast: this record {}, {} dropped",
                            if trimmed { "trimmed to its downcast" } else { "kept" },
                            dropped.replace(',', ", ")
                        )
                    }
                    "one_record" => "full cast in one record: upcast dropped".into(),
                    "up_only" => "upcast records only: kept and sorted".into(),
                    "kept_whole" => "kept whole: temperature or salinity only in the upcast".into(),
                    other => other.to_string(),
                };
                rows.push(vec![
                    file.clone(),
                    record.clone(),
                    want.clone(),
                    label.to_string(),
                    result,
                    fmt_int(num(r, "n_kept")),
                    fmt_int(num(r, "n_dropped")),
                    fmt_pres_range(&cell(r, "pres_min_kept"), &cell(r, "pres_max_kept")),
                ]);
            }
        }
        if !found {
            let product = if only.is_empty() {
                String::new()
            } else {
                stems.iter().find(|(s, _)| *s == only).map(|(_, l)| l.clone()).unwrap_or(only.clone())
            };
            rows.push(vec![
                file,
                record,
                want,
                product,
                "not handled: sorted as before".into(),
                String::new(),
                String::new(),
                String::new(),
            ]);
        }
    }
    let mut files = vec![path_str(check)];
    files.extend(lists.iter().map(|(s, _, _)| path_str(&dir.join(format!("{s}.profiles.tsv")))));
    Ok(Section {
        level: 1,
        title: "Casts to check".into(),
        desc: DESC_CHECK.into(),
        files,
        tables: vec![Table {
            title: None,
            desc: String::new(),
            headers: strs(&["File", "Record", "Expected", "Product", "Result", "Kept", "Dropped", "Pressure kept (dbar)"]),
            rows,
        }],
    })
}
