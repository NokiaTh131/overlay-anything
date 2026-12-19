#![allow(dead_code)]
//! Shared test helpers.

use serde_json::Value;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

pub fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

pub fn fixture(rel: &str) -> String {
    let p = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(rel);
    std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display()))
}

/// A fresh, unique, empty temp directory.
pub fn temp_dir(name: &str) -> PathBuf {
    static N: AtomicUsize = AtomicUsize::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let d = std::env::temp_dir().join(format!(
        "oa-pipeline-test-{name}-{}-{nanos}-{}",
        std::process::id(),
        N.fetch_add(1, Ordering::SeqCst)
    ));
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// JSON equality where numbers compare by value (`1` == `1.0`).
pub fn json_eq(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => x.as_f64() == y.as_f64(),
        (Value::Array(x), Value::Array(y)) => {
            x.len() == y.len() && x.iter().zip(y).all(|(p, q)| json_eq(p, q))
        }
        (Value::Object(x), Value::Object(y)) => {
            x.len() == y.len()
                && x.iter()
                    .all(|(k, v)| y.get(k).is_some_and(|w| json_eq(v, w)))
        }
        _ => a == b,
    }
}

/// Drop keys the Rust model omits when empty (`ext`, `data`, `conditions` = {},
/// `aliases` = []), so serde round-trips compare equal.
pub fn normalize(v: &Value) -> Value {
    let mut v = v.clone();
    if let Some(o) = v.as_object_mut() {
        for k in ["ext", "data", "conditions"] {
            if o.get(k)
                .is_some_and(|x| x.as_object().is_some_and(|m| m.is_empty()) || x.is_null())
            {
                o.remove(k);
            }
        }
        if o.get("aliases")
            .is_some_and(|x| x.as_array().is_some_and(|a| a.is_empty()))
        {
            o.remove("aliases");
        }
    }
    v
}

/// Write a cache record for `title` as the wiki client would.
pub fn write_cache(cache_dir: &std::path::Path, title: &str, wikitext: &str) {
    let page = oa_pipeline::wiki::CachedPage {
        title: title.into(),
        resolved_title: title.replace('_', " "),
        source_url: oa_pipeline::util::page_url("https://stardewvalleywiki.com/", title),
        retrieved_at: "2026-12-18T12:00:00Z".into(),
        revision_timestamp: Some("2026-11-01T00:00:00Z".into()),
        wikitext: wikitext.into(),
    };
    let p = oa_pipeline::wiki::cache_path(cache_dir, title);
    std::fs::create_dir_all(cache_dir).unwrap();
    std::fs::write(p, serde_json::to_string_pretty(&page).unwrap()).unwrap();
}
