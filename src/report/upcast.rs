//! `report upcast`: one page on the full down-and-up casts of every product.
//!
//! Reads, under `<report_dir>/convert/upcast/`:
//!
//! - `<stem>.summary.tsv` and `<stem>.profiles.tsv`, written by
//!   `concat convert --upcast-report`, for every stem given;
//! - `sweep/L<levels>_R<rise>/<stem>.summary.tsv`, the same summaries at other
//!   settings (written by `convert_data.sh sweep`), when present;
//! - a list of casts to check (`check.tsv`, or `--check`), when present: columns
//!   `filename` and `profile_no`, and optionally `stem` (limit the lookup to one
//!   product) and `expected` (free text shown beside the result).
//!
//! Sections whose files are absent are left out. The page uses the same Markdown
//! and HTML renderers as `report summary`.

use std::error::Error;
use std::fs::File;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use super::summary::{fmt_int, parse_u64, path_str, render_html, render_md, Section, Table, Tsv};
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

const DESC_PRODUCTS: &str = "Full CTD casts found by the merge (`concat convert`) before it sorts \
    each profile by pressure, for every product. The merge keeps the downcast and drops the upcast: \
    the levels after the deepest one for a cast in one record, the upcast records for a cast split \
    over records of the same file, platform, time and position. Groups of upcast records only are \
    kept and sorted, since they are the only copy. Each product's own page breaks these down further.";

const DESC_SWEEP: &str = "The same counts at other settings, to choose the thresholds. \"Levels\" is \
    the fewest levels a pass needs (`--min-upcast-levels`); \"Rise\" is the smallest share of the \
    record's pressure range it must span (`--min-upcast-rise`). The default row is marked.";

const DESC_CHECK: &str = "Casts picked for checking by hand, with what the merge did to them at the \
    settings of the product table. A record not in a product's upcast list was not handled: it is \
    sorted as before.";

/// The default settings, marked in the sweep tables.
const DEFAULT_SETTING: (u64, &str) = (crate::upcast::DEFAULT_MIN_LEVELS as u64, "0.5");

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
    sections.extend(products_section(&dir, o.stems)?);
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
const COUNT_COLS: [&str; 7] =
    ["n_one_record", "n_split_records", "n_up_only", "n_records_dropped", "n_levels_dropped", "n_platforms", "n_files"];

fn products_section(dir: &Path, stems: &[(String, String)]) -> Result<Option<Section>, Box<dyn Error>> {
    let mut rows = Vec::new();
    let mut files = Vec::new();
    let mut totals = [0u64; COUNT_COLS.len()];
    let mut settings = std::collections::BTreeSet::new();
    for (stem, label) in stems {
        let path = dir.join(format!("{stem}.summary.tsv"));
        if !path.exists() {
            continue;
        }
        let t = Tsv::read(&path)?;
        let mode = first(&t, "upcast");
        settings.insert((mode.clone(), first(&t, "min_upcast_levels"), first(&t, "min_upcast_rise")));
        let mut row = vec![label.clone(), if mode == "keep" { "kept".into() } else { "dropped".into() }];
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
            row.push(if i >= 5 { String::new() } else { fmt_int(*n) });
        }
        rows.push(row);
    }
    let setting = if settings.len() == 1 {
        let (mode, l, r) = settings.iter().next().unwrap();
        if mode == "keep" {
            "Settings: upcasts kept (`--upcast keep`).".to_string()
        } else {
            format!("Settings: at least {l} levels per pass, rising at least {r} of the record's pressure range.")
        }
    } else {
        "The products were merged with different settings; see each product's summary TSV.".to_string()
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
                "Records dropped",
                "Levels dropped",
                "Platforms",
                "Files",
            ]),
            rows,
        }],
    }))
}

/// `L<levels>_R<rise>` sub-directories of `sweep/`, sorted by levels then rise.
fn sweep_settings(dir: &Path) -> Vec<(u64, String, PathBuf)> {
    let Ok(entries) = std::fs::read_dir(dir.join("sweep")) else { return Vec::new() };
    let mut out: Vec<(u64, String, PathBuf)> = entries
        .filter_map(|e| e.ok())
        .filter(|e| e.path().is_dir())
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().to_string();
            let (l, r) = name.strip_prefix('L')?.split_once("_R")?;
            r.parse::<f64>().ok()?;
            Some((l.parse::<u64>().ok()?, r.to_string(), e.path()))
        })
        .collect();
    out.sort_by(|a, b| {
        a.0.cmp(&b.0).then_with(|| a.1.parse::<f64>().unwrap().partial_cmp(&b.1.parse::<f64>().unwrap()).unwrap())
    });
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
        for (l, r, path) in &settings {
            let f = path.join(format!("{stem}.summary.tsv"));
            if !f.exists() {
                continue;
            }
            let t = Tsv::read(&f)?;
            let is_default = *l == DEFAULT_SETTING.0 && r.parse::<f64>().ok() == DEFAULT_SETTING.1.parse::<f64>().ok();
            let mut row = vec![
                if is_default { format!("{l} (default)") } else { l.to_string() },
                r.clone(),
            ];
            for c in &COUNT_COLS[..5] {
                row.push(fmt_int(t.sum_u64(c)));
            }
            rows.push(row);
        }
        if !rows.is_empty() {
            tables.push(Table {
                title: Some(label.clone()),
                desc: String::new(),
                headers: strs(&["Levels", "Rise", "In one record", "Split", "Upcast only", "Records dropped", "Levels dropped"]),
                rows,
            });
        }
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
                    "split_records" => format!(
                        "split cast: this record kept, {} dropped",
                        dropped.replace(',', ", ")
                    ),
                    "one_record" => "full cast in one record: upcast dropped".into(),
                    "up_only" => "upcast records only: kept and sorted".into(),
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
                    format!("{} to {}", cell(r, "pres_min_kept"), cell(r, "pres_max_kept")),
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
