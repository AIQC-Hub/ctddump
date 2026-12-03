//! Which ctddump version and step wrote a Parquet file (0.43 on).
//!
//! Every step that writes Parquet stamps its output's key-value metadata:
//!
//! | Key | Value |
//! |---|---|
//! | `ctddump_version` | the version that wrote the file |
//! | `ctddump_step` | the step (`convert`, `markpres`, `concat`, `filter`, ...) |
//! | `ctddump_settings` | the step's settings, a JSON object |
//! | `ctddump_history` | the earlier steps, a JSON list, oldest first |
//!
//! A history entry is `{"step", "version", "settings", "files"}`: a step that
//! wrote an input or one of its inputs, with the number of files it wrote on
//! the way. Files with the same entry are counted together, so the per-file
//! history of `concat`'s thousands of inputs stays a few entries. An input
//! without ctddump metadata (written before 0.43) gives an entry whose step,
//! version and settings are null. Keys of other tools are kept when every
//! input that has the key agrees on its value.
//!
//! Polars 0.43.1's writers cannot write key-value metadata, so [`stamp`]
//! rewrites the footer of the finished file: it reads the file metadata
//! (Thrift), sets the keys and writes it back in place of the old footer. The
//! data pages are not touched.

use std::error::Error;
use std::fs::OpenOptions;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::Path;

use parquet_format_safe::thrift::protocol::{TCompactInputProtocol, TCompactOutputProtocol};
use parquet_format_safe::{FileMetaData, KeyValue};
use serde_json::{json, Map, Value};

pub const KEY_VERSION: &str = "ctddump_version";
pub const KEY_STEP: &str = "ctddump_step";
pub const KEY_SETTINGS: &str = "ctddump_settings";
pub const KEY_HISTORY: &str = "ctddump_history";
const OUR_KEYS: [&str; 4] = [KEY_VERSION, KEY_STEP, KEY_SETTINGS, KEY_HISTORY];
/// Written by Polars (and Arrow) for the file itself: never carried over.
const ARROW_SCHEMA: &str = "ARROW:schema";

/// The version stamped into every file.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// One step's stamp: its name and settings.
#[derive(Debug, Clone)]
pub struct Step {
    pub name: String,
    pub settings: Map<String, Value>,
}

impl Step {
    pub fn new(name: &str) -> Self {
        Step { name: name.to_string(), settings: Map::new() }
    }

    /// Add a setting (anything `serde_json` can turn into a value).
    pub fn with(mut self, key: &str, v: impl serde::Serialize) -> Self {
        self.settings.insert(key.to_string(), serde_json::to_value(v).unwrap_or(Value::Null));
        self
    }
}

/// Read a Parquet file's footer: its file metadata and where the footer starts.
fn read_footer(f: &mut std::fs::File) -> Result<(FileMetaData, u64), Box<dyn Error>> {
    let size = f.seek(SeekFrom::End(0))?;
    if size < 12 {
        return Err("too small for a Parquet file".into());
    }
    let mut tail = [0u8; 8];
    f.seek(SeekFrom::End(-8))?;
    f.read_exact(&mut tail)?;
    if &tail[4..] != b"PAR1" {
        return Err("no Parquet footer".into());
    }
    let len = u32::from_le_bytes(tail[..4].try_into().expect("four bytes")) as u64;
    if len + 8 > size - 4 {
        return Err("bad Parquet footer length".into());
    }
    let start = size - 8 - len;
    let mut buf = vec![0u8; len as usize];
    f.seek(SeekFrom::Start(start))?;
    f.read_exact(&mut buf)?;
    let mut prot = TCompactInputProtocol::new(&buf[..], buf.len() * 4 + 1024);
    let meta = FileMetaData::read_from_in_protocol(&mut prot).map_err(|e| format!("cannot read the Parquet footer: {e}"))?;
    Ok((meta, start))
}

/// Key-value metadata: each key with its value, if any.
pub type KeyValues = Vec<(String, Option<String>)>;

/// A Parquet file's key-value metadata (empty when it has none).
pub fn read_kv(path: &Path) -> Result<KeyValues, Box<dyn Error>> {
    let mut f = std::fs::File::open(path).map_err(|e| format!("Cannot open {}: {}", path.display(), e))?;
    let (meta, _) = read_footer(&mut f).map_err(|e| format!("{}: {}", path.display(), e))?;
    Ok(meta.key_value_metadata.unwrap_or_default().into_iter().map(|kv| (kv.key, kv.value)).collect())
}

/// The history entries and foreign keys that inputs pass on.
#[derive(Debug, Default)]
pub struct Inherited {
    /// Entries (without `files`) and the number of inputs carrying each, in
    /// first-seen order.
    entries: Vec<(Value, u64)>,
    /// Keys of other tools: `None` once two inputs disagree.
    foreign: Vec<(String, Option<Option<String>>)>,
}

impl Inherited {
    /// Add one input's metadata.
    pub fn add(&mut self, kv: &[(String, Option<String>)]) {
        let get = |k: &str| kv.iter().find(|(key, _)| key == k).and_then(|(_, v)| v.clone());
        // Its own earlier steps (with their file counts), then its own step.
        let mut entries: Vec<(Value, u64)> = Vec::new();
        if let Some(Value::Array(h)) = get(KEY_HISTORY).and_then(|h| serde_json::from_str(&h).ok()) {
            for mut e in h {
                let n = e.get("files").and_then(Value::as_u64).unwrap_or(1);
                if let Value::Object(m) = &mut e {
                    m.remove("files");
                }
                entries.push((e, n));
            }
        }
        let settings = get(KEY_SETTINGS).and_then(|s| serde_json::from_str::<Value>(&s).ok()).unwrap_or(Value::Null);
        entries.push((
            match get(KEY_STEP) {
                Some(step) => json!({"step": step, "version": get(KEY_VERSION), "settings": settings}),
                None => json!({"step": null, "version": null, "settings": null}),
            },
            1,
        ));
        for (e, n) in entries {
            match self.entries.iter_mut().find(|(x, _)| *x == e) {
                Some((_, c)) => *c += n,
                None => self.entries.push((e, n)),
            }
        }
        for (k, v) in kv {
            if OUR_KEYS.contains(&k.as_str()) || k == ARROW_SCHEMA {
                continue;
            }
            match self.foreign.iter_mut().find(|(key, _)| key == k) {
                Some((_, slot)) => {
                    if slot.as_ref().is_some_and(|x| x != v) {
                        *slot = None;
                    }
                }
                None => self.foreign.push((k.clone(), Some(v.clone()))),
            }
        }
    }

    /// Add the metadata of each input file.
    pub fn from_files<P: AsRef<Path>>(inputs: &[P]) -> Result<Self, Box<dyn Error>> {
        let mut h = Inherited::default();
        for p in inputs {
            h.add(&read_kv(p.as_ref())?);
        }
        Ok(h)
    }

    /// The history as stamped: each entry with its `files` count.
    pub fn history(&self) -> Value {
        Value::Array(
            self.entries
                .iter()
                .map(|(e, n)| {
                    let mut e = e.clone();
                    if let Value::Object(m) = &mut e {
                        m.insert("files".to_string(), json!(n));
                    }
                    e
                })
                .collect(),
        )
    }
}

/// Stamp `dest` (a finished Parquet file) with `step` and what `inherited`
/// passes on (see the module docs).
pub fn stamp_with(dest: &Path, step: &Step, inherited: &Inherited) -> Result<(), Box<dyn Error>> {
    let mut f = OpenOptions::new()
        .read(true)
        .write(true)
        .open(dest)
        .map_err(|e| format!("Cannot open {}: {}", dest.display(), e))?;
    let (mut meta, start) = read_footer(&mut f).map_err(|e| format!("{}: {}", dest.display(), e))?;
    let mut kv: Vec<KeyValue> = meta
        .key_value_metadata
        .take()
        .unwrap_or_default()
        .into_iter()
        .filter(|kv| !OUR_KEYS.contains(&kv.key.as_str()))
        .collect();
    for (k, v) in &inherited.foreign {
        if let Some(v) = v {
            if !kv.iter().any(|x| &x.key == k) {
                kv.push(KeyValue::new(k.clone(), v.clone()));
            }
        }
    }
    kv.push(KeyValue::new(KEY_VERSION.to_string(), VERSION.to_string()));
    kv.push(KeyValue::new(KEY_STEP.to_string(), step.name.clone()));
    kv.push(KeyValue::new(KEY_SETTINGS.to_string(), Value::Object(step.settings.clone()).to_string()));
    kv.push(KeyValue::new(KEY_HISTORY.to_string(), inherited.history().to_string()));
    meta.key_value_metadata = Some(kv);

    let mut buf: Vec<u8> = Vec::new();
    {
        let mut prot = TCompactOutputProtocol::new(&mut buf);
        meta.write_to_out_protocol(&mut prot).map_err(|e| format!("cannot write the Parquet footer: {e}"))?;
    }
    f.set_len(start)?;
    f.seek(SeekFrom::Start(start))?;
    f.write_all(&buf)?;
    f.write_all(&(buf.len() as u32).to_le_bytes())?;
    f.write_all(b"PAR1")?;
    f.flush()?;
    Ok(())
}

/// Stamp `dest` with `step`, passing on the metadata of `inputs`.
pub fn stamp<P: AsRef<Path>>(dest: &Path, step: &Step, inputs: &[P]) -> Result<(), Box<dyn Error>> {
    let inherited = Inherited::from_files(inputs)?;
    stamp_with(dest, step, &inherited)
}

#[cfg(test)]
mod tests {
    use super::*;
    use polars::prelude::*;

    fn write(path: &Path) {
        let mut df = df!("a" => [1i32, 2, 3], "b" => ["x", "y", "z"]).unwrap();
        ParquetWriter::new(std::fs::File::create(path).unwrap()).finish(&mut df).unwrap();
    }

    fn get(kv: &[(String, Option<String>)], k: &str) -> Option<String> {
        kv.iter().find(|(key, _)| key == k).and_then(|(_, v)| v.clone())
    }

    #[test]
    fn a_stamp_keeps_the_data_and_the_history_of_the_inputs() {
        let dir = tempfile::tempdir().unwrap();
        let (a, b, c) = (dir.path().join("a.parquet"), dir.path().join("b.parquet"), dir.path().join("c.parquet"));
        for p in [&a, &b, &c] {
            write(p);
        }
        // a and b: written by "markpres" with the same settings; c: before 0.43.
        let s = Step::new("markpres").with("min_drop", 0.0);
        stamp(&a, &s, &[] as &[&Path]).unwrap();
        stamp(&b, &s, &[] as &[&Path]).unwrap();
        let out = dir.path().join("out.parquet");
        write(&out);
        stamp(&out, &Step::new("concat").with("renumber", true), &[&a, &b, &c]).unwrap();

        let kv = read_kv(&out).unwrap();
        assert_eq!(get(&kv, KEY_STEP).as_deref(), Some("concat"));
        assert_eq!(get(&kv, KEY_VERSION).as_deref(), Some(VERSION));
        assert_eq!(get(&kv, KEY_SETTINGS).as_deref(), Some(r#"{"renumber":true}"#));
        let h: Value = serde_json::from_str(&get(&kv, KEY_HISTORY).unwrap()).unwrap();
        assert_eq!(
            h,
            json!([
                {"step": "markpres", "version": VERSION, "settings": {"min_drop": 0.0}, "files": 2},
                {"step": null, "version": null, "settings": null, "files": 1},
            ])
        );
        assert!(get(&kv, ARROW_SCHEMA).is_some(), "Polars' own key stays");
        // The data reads back unchanged, and a later step stacks on top.
        let df = ParquetReader::new(std::fs::File::open(&out).unwrap()).finish().unwrap();
        assert_eq!(df.height(), 3);
        let next = dir.path().join("next.parquet");
        write(&next);
        stamp(&next, &Step::new("filter"), &[&out]).unwrap();
        let h: Value = serde_json::from_str(&get(&read_kv(&next).unwrap(), KEY_HISTORY).unwrap()).unwrap();
        let steps: Vec<Value> = h.as_array().unwrap().iter().map(|e| e["step"].clone()).collect();
        assert_eq!(steps, [json!("markpres"), json!(null), json!("concat")]);
        let files: Vec<Value> = h.as_array().unwrap().iter().map(|e| e["files"].clone()).collect();
        assert_eq!(files, [json!(2), json!(1), json!(1)]);
    }
}
