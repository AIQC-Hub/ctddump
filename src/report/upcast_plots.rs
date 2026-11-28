//! `report upcast-plots`: the records whose upcast outcome depends on the setting.
//!
//! Reads the measures TSVs of the settings sweep
//! (`<report_dir>/convert/upcast/sweep/L<levels>_R<rise>_D<dbar>/<stem>.measures.tsv`,
//! written by `convert_data.sh sweep`). For each setting that changes one
//! parameter from the default, it lists the records whose outcome differs from
//! the default, and plots a sample of them: pressure against level index from
//! the per-file Parquet, with the deepest level and the dropped levels marked,
//! each record named by file, record, platform, time and position so it can be
//! found elsewhere. The page is Markdown with inline SVG (or HTML), for the
//! summary site.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::error::Error;
use std::fs::File;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use polars::prelude::*;

use super::summary::{fmt_int, Tsv};
use super::upcast::{changed, fmt_num, sweep_settings, Setting, DEFAULT_SETTING};
use crate::cli::SummaryFormat;

/// One product: its stem, the directory of its per-file Parquet, and a label.
pub struct Product {
    pub stem: String,
    pub parquet_dir: PathBuf,
    pub label: String,
}

/// Everything [`run`] needs.
pub struct Opts<'a> {
    pub report_dir: &'a Path,
    pub format: SummaryFormat,
    /// Page title; defaults to `Full casts: records that change`.
    pub title: Option<&'a str>,
    pub products: &'a [Product],
    /// Records plotted per comparison.
    pub per_comparison: usize,
    pub output: Option<&'a Path>,
}

/// A record: (filename, platform_code, profile_no).
type Key = (String, String, u32);

/// What the measures TSV says about one record at one setting.
#[derive(Clone)]
struct Info {
    outcome: String,
    class: String,
    timestamp: String,
    lon: String,
    lat: String,
    n_pres: String,
    n_after: String,
    pres_max: f64,
    rise_dbar: String,
    rise_share: String,
    descent_share: String,
}

/// One record whose outcome differs between the default and another setting.
struct Change {
    product: usize,
    key: Key,
    at_default: String,
    at_setting: String,
    info: Info,
}

const DESC_INTRO: &str = "The records whose outcome depends on the setting. Each setting below \
    changes one parameter from the default; a record is listed when the step treats it differently \
    there than at the default (\"sorted\" means left alone). The plots show pressure against level \
    index, as stored, with the deepest level circled and, in red, the levels the step drops at the \
    default or at the other setting. If the \
    records that a stricter setting would leave alone look like casts, the looser setting is right; \
    if they look like noise or partial passes, the stricter one.";

const DESC_NO_SWEEP: &str = "No settings sweep was found. Run `convert_data.sh sweep` to write the \
    measures at each setting to report/convert/upcast/sweep/.";

/// Write the page to `o.output` (or stdout).
pub fn run(o: Opts) -> Result<(), Box<dyn Error>> {
    let dir = o.report_dir.join("convert/upcast");
    let settings = sweep_settings(&dir);
    let mut page = Page::new(o.format, o.title.unwrap_or("Full casts: records that change"));
    let Some((_, default_dir)) = settings.iter().find(|(s, _)| changed(s) == "default") else {
        page.para(DESC_NO_SWEEP);
        return write_out(o.output, &page.finish());
    };
    page.para(DESC_INTRO);
    page.para(&format!(
        "Default: at least {} levels per pass, a rise of at least {} of the record's pressure range and \
         at least {} dbar.",
        DEFAULT_SETTING.0,
        fmt_num(DEFAULT_SETTING.1),
        fmt_num(DEFAULT_SETTING.2)
    ));

    // Measures at the default, per product.
    let defaults: Vec<HashMap<Key, Info>> =
        o.products.iter().map(|p| read_measures(&default_dir.join(format!("{}.measures.tsv", p.stem)))).collect::<Result<_, _>>()?;

    // The comparisons: every one-parameter change from the default.
    let mut comparisons: Vec<(Setting, Vec<Change>)> = Vec::new();
    for (st, path) in &settings {
        if !matches!(changed(st), "levels" | "rise" | "floor") {
            continue;
        }
        let mut changes = Vec::new();
        for (pi, p) in o.products.iter().enumerate() {
            let f = path.join(format!("{}.measures.tsv", p.stem));
            if !f.exists() {
                continue;
            }
            let at = read_measures(&f)?;
            let keys: HashSet<&Key> = defaults[pi].keys().chain(at.keys()).collect();
            let mut keys: Vec<&Key> = keys.into_iter().collect();
            keys.sort();
            for k in keys {
                let (d, s) = (defaults[pi].get(k), at.get(k));
                let od = d.map_or("sorted", |i| i.outcome.as_str());
                let os = s.map_or("sorted", |i| i.outcome.as_str());
                if od != os {
                    changes.push(Change {
                        product: pi,
                        key: k.clone(),
                        at_default: od.to_string(),
                        at_setting: os.to_string(),
                        info: s.or(d).cloned().unwrap(),
                    });
                }
            }
        }
        comparisons.push((*st, changes));
    }

    // Overview table.
    let mut rows = Vec::new();
    for (st, changes) in &comparisons {
        for (pi, p) in o.products.iter().enumerate() {
            let mine: Vec<&Change> = changes.iter().filter(|c| c.product == pi).collect();
            let mut tr: BTreeMap<(String, String), u64> = BTreeMap::new();
            for c in &mine {
                *tr.entry((c.at_default.clone(), c.at_setting.clone())).or_default() += 1;
            }
            let mut tr: Vec<_> = tr.into_iter().collect();
            tr.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
            let text = tr
                .iter()
                .map(|((a, b), n)| format!("{a} to {b}: {}", fmt_int(*n)))
                .collect::<Vec<_>>()
                .join("; ");
            rows.push(vec![setting_label(st), p.label.clone(), fmt_int(mine.len() as u64), text]);
        }
    }
    page.heading(2, "Records that change outcome");
    page.table(&["Setting", "Product", "Records", "Default to setting"], &rows);

    // Pick the records to plot, then read their pressures once per file.
    let picks: Vec<(usize, Vec<&Change>)> =
        comparisons.iter().enumerate().map(|(i, (_, ch))| (i, pick(ch, o.products, o.per_comparison))).collect();
    let mut wanted: HashMap<(usize, String), HashSet<(String, u32)>> = HashMap::new();
    for (_, sel) in &picks {
        for c in sel {
            wanted.entry((c.product, c.key.0.clone())).or_default().insert((c.key.1.clone(), c.key.2));
        }
    }
    let mut pressures: HashMap<(usize, Key), Vec<f32>> = HashMap::new();
    for ((pi, file), recs) in &wanted {
        let path = o.products[*pi].parquet_dir.join(format!("{file}.parquet"));
        for ((pc, pn), p) in read_pressures(&path, recs)? {
            pressures.insert((*pi, (file.clone(), pc, pn)), p);
        }
    }

    for param in ["levels", "rise", "floor"] {
        let mine: Vec<&(usize, Vec<&Change>)> =
            picks.iter().filter(|(i, _)| changed(&comparisons[*i].0) == param).collect();
        if mine.is_empty() {
            continue;
        }
        page.heading(2, match param {
            "levels" => "Levels per pass",
            "rise" => "Rise as a share of the pressure range",
            _ => "Rise in dbar (floor)",
        });
        for (i, sel) in mine {
            let (st, all) = &comparisons[*i];
            page.heading(3, &format!("{} against the default", setting_label(st)));
            if sel.is_empty() {
                page.para("No record changes outcome.");
                continue;
            }
            page.para(&format!(
                "{} of the {} records that change, spread over products and platforms.",
                sel.len(),
                fmt_int(all.len() as u64)
            ));
            let mut figs = String::from("<div style=\"display:flex;flex-wrap:wrap;gap:1rem\">\n");
            for c in sel {
                let p = pressures.get(&(c.product, c.key.clone()));
                figs.push_str(&figure(c, &o.products[c.product], st, p.map(Vec::as_slice)));
            }
            figs.push_str("</div>\n");
            page.raw(&figs);
        }
    }
    write_out(o.output, &page.finish())
}

fn write_out(output: Option<&Path>, text: &str) -> Result<(), Box<dyn Error>> {
    let mut w: Box<dyn Write> = match output {
        Some(p) => Box::new(File::create(p).map_err(|e| format!("Cannot create {}: {}", p.display(), e))?),
        None => Box::new(io::stdout().lock()),
    };
    w.write_all(text.as_bytes())?;
    w.flush()?;
    Ok(())
}

fn setting_label(s: &Setting) -> String {
    match changed(s) {
        "levels" => format!("Levels {}", s.0),
        "rise" => format!("Rise {}", fmt_num(s.1)),
        "floor" => format!("Floor {} dbar", fmt_num(s.2)),
        "default" => "Default".into(),
        _ => format!("Levels {}, rise {}, floor {} dbar", s.0, fmt_num(s.1), fmt_num(s.2)),
    }
}

/// Measures TSV -> record -> info. A missing file is empty.
fn read_measures(path: &Path) -> Result<HashMap<Key, Info>, Box<dyn Error>> {
    let mut out = HashMap::new();
    if !path.exists() {
        return Ok(out);
    }
    let t = Tsv::read(path)?;
    let idx = |n: &str| t.col(n);
    let cell = |r: &[String], n: &str| idx(n).and_then(|i| r.get(i)).cloned().unwrap_or_default();
    for r in &t.rows {
        let Ok(pn) = cell(r, "profile_no").parse::<u32>() else { continue };
        out.insert(
            (cell(r, "filename"), cell(r, "platform_code"), pn),
            Info {
                outcome: cell(r, "outcome"),
                class: cell(r, "class"),
                timestamp: cell(r, "profile_timestamp"),
                lon: cell(r, "longitude"),
                lat: cell(r, "latitude"),
                n_pres: cell(r, "n_pres"),
                n_after: cell(r, "n_after"),
                pres_max: cell(r, "pres_max").parse().unwrap_or(f64::NAN),
                rise_dbar: cell(r, "rise_dbar"),
                rise_share: cell(r, "rise_share"),
                descent_share: cell(r, "descent_share"),
            },
        );
    }
    Ok(out)
}

/// A shallow record: one whose deepest level is at most this deep (dbar).
const SHALLOW_DBAR: f64 = 20.0;

/// Choose up to `n` changes, spread over products and platforms. Shallow Baltic
/// records (stem with `_bo`, deepest level at most 20 dbar) come first, up to a
/// third of the sample, then one record per (product, platform) in turn.
fn pick<'a>(changes: &'a [Change], products: &[Product], n: usize) -> Vec<&'a Change> {
    let mut groups: BTreeMap<(usize, &str), Vec<&Change>> = BTreeMap::new();
    for c in changes {
        groups.entry((c.product, c.key.1.as_str())).or_default().push(c);
    }
    let mut taken: HashSet<*const Change> = HashSet::new();
    let mut out = Vec::new();
    let round_robin = |filter: &dyn Fn(&Change) -> bool, limit: usize, out: &mut Vec<&'a Change>, taken: &mut HashSet<*const Change>| {
        let mut cursors: Vec<(&Vec<&'a Change>, usize)> = groups.values().map(|g| (g, 0)).collect();
        loop {
            let mut progressed = false;
            for (g, at) in cursors.iter_mut() {
                if out.len() >= limit {
                    return;
                }
                while *at < g.len() && (taken.contains(&(g[*at] as *const Change)) || !filter(g[*at])) {
                    *at += 1;
                }
                if *at < g.len() {
                    taken.insert(g[*at] as *const Change);
                    out.push(g[*at]);
                    *at += 1;
                    progressed = true;
                }
            }
            if !progressed {
                return;
            }
        }
    };
    let shallow_baltic =
        |c: &Change| products[c.product].stem.contains("_bo") && c.info.pres_max <= SHALLOW_DBAR;
    round_robin(&shallow_baltic, n.div_ceil(3).min(n), &mut out, &mut taken);
    round_robin(&|_| true, n, &mut out, &mut taken);
    out
}

/// The finite pressures, in stored order, of the wanted `(platform, record)`s
/// of one per-file Parquet. A missing file gives nothing.
/// A record of one file: (platform_code, profile_no).
type FileRecord = (String, u32);
/// Each wanted record of one file with its finite pressures, in stored order.
type RecordPressures = Vec<(FileRecord, Vec<f32>)>;

fn read_pressures(path: &Path, wanted: &HashSet<FileRecord>) -> Result<RecordPressures, Box<dyn Error>> {
    if !path.exists() {
        return Ok(Vec::new());
    }
    let nos: Vec<u32> = wanted.iter().map(|w| w.1).collect::<HashSet<_>>().into_iter().collect();
    let mut cond = lit(false);
    for n in &nos {
        cond = cond.or(col("profile_no").cast(DataType::UInt32).eq(lit(*n)));
    }
    let df = LazyFrame::scan_parquet(path, crate::convert::common::seq_scan_args())
        .map_err(|e| format!("Cannot scan {}: {}", path.display(), e))?
        .select([
            col("platform_code").cast(DataType::String),
            col("profile_no").cast(DataType::UInt32),
            col("pres").cast(DataType::Float32),
        ])
        .filter(cond)
        .collect()
        .map_err(|e| format!("Cannot read {}: {}", path.display(), e))?;
    let pc = df.column("platform_code")?.str()?;
    let pn = df.column("profile_no")?.u32()?;
    let pres = df.column("pres")?.f32()?;
    let mut out: BTreeMap<FileRecord, Vec<f32>> = BTreeMap::new();
    for i in 0..df.height() {
        let key = (pc.get(i).unwrap_or("").to_string(), pn.get(i).unwrap_or(0));
        if !wanted.contains(&key) {
            continue;
        }
        if let Some(v) = pres.get(i).filter(|v| v.is_finite()) {
            out.entry(key).or_default().push(v);
        }
    }
    Ok(out.into_iter().collect())
}

/// A coordinate to 5 decimals (the TSVs carry the f32 value widened to f64).
fn round5(v: &str) -> String {
    v.parse::<f64>().map_or_else(|_| v.to_string(), |x| format!("{x:.5}"))
}

fn esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

/// Levels dropped under an outcome, given the deepest index `k` of `n` levels.
fn dropped(outcome: &str, k: usize, n: usize) -> std::ops::Range<usize> {
    match outcome {
        "trimmed" => k + 1..n,
        "dropped" => 0..n,
        _ => 0..0,
    }
}

/// One plot with its caption, as an HTML `<figure>`.
fn figure(c: &Change, p: &Product, st: &Setting, pres: Option<&[f32]>) -> String {
    let (file, platform, record) = (&c.key.0, &c.key.1, c.key.2);
    let i = &c.info;
    let caption = format!(
        "<b>{}</b> record {} ({})<br>{}, {}, {}; {}<br>default: {}; {}: {}<br>class {}; {} levels, {} after the \
         deepest; rise {} dbar ({} of the range); descent {} of the range",
        esc(file),
        record,
        esc(platform),
        esc(&i.timestamp),
        esc(&round5(&i.lon)),
        esc(&round5(&i.lat)),
        esc(&p.label),
        esc(&c.at_default),
        esc(&setting_label(st).to_lowercase()),
        esc(&c.at_setting),
        esc(&i.class),
        esc(&i.n_pres),
        esc(&i.n_after),
        esc(&i.rise_dbar),
        esc(&i.rise_share),
        esc(&i.descent_share),
    );
    let svg = match pres {
        Some(v) if !v.is_empty() => svg(v, &c.at_default, &c.at_setting),
        _ => "<p><i>Per-file Parquet not found; no plot.</i></p>".to_string(),
    };
    format!(
        "<figure style=\"margin:0;width:380px\">{svg}<figcaption style=\"font-size:0.8em;line-height:1.3\">{caption}</figcaption></figure>\n"
    )
}

/// Pressure against level index, pressure increasing downwards.
fn svg(pres: &[f32], at_default: &str, at_setting: &str) -> String {
    const W: f64 = 380.0;
    const H: f64 = 240.0;
    const ML: f64 = 46.0;
    const MR: f64 = 10.0;
    const MT: f64 = 10.0;
    const MB: f64 = 30.0;
    let n = pres.len();
    let (mut k, mut pmax, mut pmin) = (0usize, pres[0], pres[0]);
    for (j, &v) in pres.iter().enumerate() {
        if v > pmax {
            pmax = v;
            k = j;
        }
        pmin = pmin.min(v);
    }
    let (lo, hi) = if pmax > pmin { (pmin as f64, pmax as f64) } else { (pmin as f64 - 1.0, pmax as f64 + 1.0) };
    let x = |j: usize| if n > 1 { ML + j as f64 / (n - 1) as f64 * (W - ML - MR) } else { (ML + W - MR) / 2.0 };
    let y = |v: f32| MT + (v as f64 - lo) / (hi - lo) * (H - MT - MB);
    let mut drop: HashSet<usize> = dropped(at_default, k, n).collect();
    drop.extend(dropped(at_setting, k, n));

    let mut s = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{W}\" height=\"{H}\" viewBox=\"0 0 {W} {H}\" role=\"img\" \
         style=\"font-family:sans-serif;font-size:10px\">"
    );
    s.push_str(&format!(
        "<rect x=\"{ML}\" y=\"{MT}\" width=\"{}\" height=\"{}\" fill=\"none\" stroke=\"#999\"/>",
        W - ML - MR,
        H - MT - MB
    ));
    // Axis labels: pressure at top and bottom, level index at the ends.
    s.push_str(&format!("<text x=\"{}\" y=\"{}\" text-anchor=\"end\" fill=\"#888\">{:.1}</text>", ML - 4.0, MT + 8.0, lo));
    s.push_str(&format!("<text x=\"{}\" y=\"{}\" text-anchor=\"end\" fill=\"#888\">{:.1}</text>", ML - 4.0, H - MB, hi));
    s.push_str(&format!(
        "<text x=\"10\" y=\"{}\" fill=\"#888\" transform=\"rotate(-90 10 {})\" text-anchor=\"middle\">dbar</text>",
        (MT + H - MB) / 2.0,
        (MT + H - MB) / 2.0
    ));
    s.push_str(&format!("<text x=\"{ML}\" y=\"{}\" fill=\"#888\">0</text>", H - MB + 14.0));
    s.push_str(&format!("<text x=\"{}\" y=\"{}\" text-anchor=\"end\" fill=\"#888\">{}</text>", W - MR, H - MB + 14.0, n - 1));
    s.push_str(&format!("<text x=\"{}\" y=\"{}\" text-anchor=\"middle\" fill=\"#888\">level index</text>", (ML + W - MR) / 2.0, H - 4.0));
    // Deepest level.
    s.push_str(&format!(
        "<line x1=\"{0:.1}\" y1=\"{MT}\" x2=\"{0:.1}\" y2=\"{1}\" stroke=\"#888\" stroke-dasharray=\"3,3\"/>",
        x(k),
        H - MB
    ));
    // The profile.
    let pts: Vec<String> = pres.iter().enumerate().map(|(j, &v)| format!("{:.1},{:.1}", x(j), y(v))).collect();
    s.push_str(&format!("<polyline points=\"{}\" fill=\"none\" stroke=\"#4a7ab0\" stroke-width=\"1.2\"/>", pts.join(" ")));
    let dots = n <= 400;
    for (j, &v) in pres.iter().enumerate() {
        if drop.contains(&j) {
            s.push_str(&format!("<circle cx=\"{:.1}\" cy=\"{:.1}\" r=\"2.2\" fill=\"#d0453a\"/>", x(j), y(v)));
        } else if dots {
            s.push_str(&format!("<circle cx=\"{:.1}\" cy=\"{:.1}\" r=\"1.5\" fill=\"#4a7ab0\"/>", x(j), y(v)));
        }
    }
    s.push_str(&format!(
        "<circle cx=\"{:.1}\" cy=\"{:.1}\" r=\"4\" fill=\"none\" stroke=\"#222\" stroke-width=\"1.5\"/>",
        x(k),
        y(pres[k])
    ));
    s.push_str("</svg>");
    s
}

/// A minimal Markdown/HTML page writer.
struct Page {
    format: SummaryFormat,
    body: String,
    title: String,
}

impl Page {
    fn new(format: SummaryFormat, title: &str) -> Self {
        let mut p = Page { format, body: String::new(), title: title.to_string() };
        p.heading(1, title);
        p
    }

    fn heading(&mut self, level: usize, text: &str) {
        match self.format {
            SummaryFormat::Md => self.body.push_str(&format!("{} {}\n\n", "#".repeat(level), text)),
            SummaryFormat::Html => self.body.push_str(&format!("<h{level}>{}</h{level}>\n", esc(text))),
        }
    }

    fn para(&mut self, text: &str) {
        match self.format {
            SummaryFormat::Md => self.body.push_str(&format!("{text}\n\n")),
            SummaryFormat::Html => self.body.push_str(&format!("<p>{}</p>\n", esc(text))),
        }
    }

    fn table(&mut self, headers: &[&str], rows: &[Vec<String>]) {
        match self.format {
            SummaryFormat::Md => {
                self.body.push_str(&format!("| {} |\n", headers.join(" | ")));
                self.body.push_str(&format!("|{}|\n", headers.iter().map(|_| " --- ").collect::<Vec<_>>().join("|")));
                for r in rows {
                    self.body.push_str(&format!("| {} |\n", r.join(" | ")));
                }
                self.body.push('\n');
            }
            SummaryFormat::Html => {
                self.body.push_str("<table>\n<tr>");
                for h in headers {
                    self.body.push_str(&format!("<th>{}</th>", esc(h)));
                }
                self.body.push_str("</tr>\n");
                for r in rows {
                    self.body.push_str("<tr>");
                    for c in r {
                        self.body.push_str(&format!("<td>{}</td>", esc(c)));
                    }
                    self.body.push_str("</tr>\n");
                }
                self.body.push_str("</table>\n");
            }
        }
    }

    /// Raw HTML; in Markdown it stands as its own block.
    fn raw(&mut self, html: &str) {
        self.body.push_str(html);
        self.body.push('\n');
    }

    fn finish(self) -> String {
        match self.format {
            SummaryFormat::Md => self.body,
            SummaryFormat::Html => format!(
                "<!DOCTYPE html>\n<html lang=\"en\">\n<head>\n<meta charset=\"utf-8\">\n<title>{}</title>\n\
                 <style>body{{font-family:system-ui,sans-serif;max-width:80rem;margin:2rem auto;padding:0 1rem}}\
                 table{{border-collapse:collapse}}th,td{{border:1px solid #ccc;padding:.3rem .6rem}}</style>\n\
                 </head>\n<body>\n{}</body>\n</html>\n",
                esc(&self.title),
                self.body
            ),
        }
    }
}
