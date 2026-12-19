//! Seed / candidate files (`data/<game>/seed/*.json`, format in `docs/seed-format.md`).
//!
//! Expansion: `page` -> `source_url = wiki_base + page` (spaces -> `_`) unless the
//! fact sets `source_url`; `source_type` / `retrieved_at` / `confidence` from
//! `defaults` unless the fact sets them; `page` removed; everything else kept.

use crate::util::page_url;
use crate::validate::FactKind;
use crate::wiki::DEFAULT_WIKI_BASE;
use serde_json::{Map, Value};
use std::path::{Path, PathBuf};

/// One expanded candidate fact with where it came from.
#[derive(Debug, Clone, PartialEq)]
pub struct SeedFact {
    pub kind: FactKind,
    pub value: Value,
    /// e.g. `seed:npcs.json#entities[3]`
    pub origin: String,
}

/// A seed file that could not be used at all.
#[derive(Debug, Clone, PartialEq)]
pub struct SeedFileError {
    pub file: String,
    pub reason: String,
}

#[derive(Debug, Default)]
pub struct SeedSet {
    pub facts: Vec<SeedFact>,
    pub file_errors: Vec<SeedFileError>,
    /// Files read, in merge order.
    pub files: Vec<String>,
}

/// Merge order: `locations.json`, `items*.json`, `npcs*.json`, then the rest
/// alphabetically (alphabetical within each group).
pub fn ordered_seed_files(dir: &Path) -> std::io::Result<Vec<PathBuf>> {
    let mut files: Vec<PathBuf> = match std::fs::read_dir(dir) {
        Ok(rd) => rd
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| p.is_file() && p.extension().is_some_and(|x| x == "json"))
            .collect(),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        Err(e) => return Err(e),
    };
    let group = |p: &PathBuf| {
        let n = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
        if n == "locations.json" {
            0
        } else if n.starts_with("items") {
            1
        } else if n.starts_with("npcs") {
            2
        } else {
            3
        }
    };
    files.sort_by(|a, b| {
        group(a)
            .cmp(&group(b))
            .then_with(|| a.file_name().cmp(&b.file_name()))
    });
    Ok(files)
}

/// Read and expand every seed file in `dir`.
pub fn load_seed_dir(dir: &Path) -> std::io::Result<SeedSet> {
    let mut set = SeedSet::default();
    for path in ordered_seed_files(dir)? {
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("?")
            .to_string();
        set.files.push(name.clone());
        let text = match std::fs::read_to_string(&path) {
            Ok(t) => t,
            Err(e) => {
                set.file_errors.push(SeedFileError {
                    file: name,
                    reason: e.to_string(),
                });
                continue;
            }
        };
        match expand_seed_text(&name, &text) {
            Ok(facts) => set.facts.extend(facts),
            Err(reason) => set.file_errors.push(SeedFileError { file: name, reason }),
        }
    }
    Ok(set)
}

/// Expand one seed file's text. `Err` if the file is not a JSON object.
pub fn expand_seed_text(file_name: &str, text: &str) -> Result<Vec<SeedFact>, String> {
    let v: Value = serde_json::from_str(text).map_err(|e| format!("malformed JSON: {e}"))?;
    let obj = v.as_object().ok_or("seed file is not a JSON object")?;
    let defaults = obj
        .get("defaults")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let mut out = Vec::new();
    for kind in FactKind::ALL {
        let Some(arr) = obj.get(kind.array_key()) else {
            continue;
        };
        let Some(arr) = arr.as_array() else {
            return Err(format!("`{}` is not an array", kind.array_key()));
        };
        for (i, fact) in arr.iter().enumerate() {
            out.push(SeedFact {
                kind,
                value: expand_fact(fact, &defaults),
                origin: format!("seed:{file_name}#{}[{i}]", kind.array_key()),
            });
        }
    }
    Ok(out)
}

/// Expand one fact (non-objects are returned unchanged so validation rejects them).
pub fn expand_fact(fact: &Value, defaults: &Map<String, Value>) -> Value {
    let Some(obj) = fact.as_object() else {
        return fact.clone();
    };
    let mut obj = obj.clone();
    let base = defaults
        .get("wiki_base")
        .and_then(Value::as_str)
        .unwrap_or(DEFAULT_WIKI_BASE);
    if let Some(page) = obj.remove("page") {
        if !obj.contains_key("source_url") {
            if let Some(p) = page.as_str() {
                obj.insert("source_url".into(), Value::from(page_url(base, p)));
            }
        }
    }
    for key in ["source_type", "retrieved_at", "confidence"] {
        if !obj.contains_key(key) {
            if let Some(d) = defaults.get(key) {
                obj.insert(key.into(), d.clone());
            }
        }
    }
    Value::Object(obj)
}
