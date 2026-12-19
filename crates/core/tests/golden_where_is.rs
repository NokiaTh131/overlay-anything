//! Golden where_is() cases against the real Stardew pack.
//!
//! Reads `data/stardew/golden/where_is.json` (an array of cases, or
//! `{"cases": [...]}`) and `data/stardew/stardew.pack.sqlite`. While either
//! file is missing the test FAILS (the pack is committed in the repo); set
//! `OA_ALLOW_MISSING_PACK=1` to skip instead (e.g. while rebuilding data).
mod common;

use oa_core::{Pack, Season, Weather, WhereIsQuery};
use serde_json::Value;

fn require() -> bool {
    !std::env::var("OA_ALLOW_MISSING_PACK").is_ok_and(|v| v == "1")
}

fn time_of(v: &Value) -> Option<u16> {
    match v {
        Value::Number(n) => n.as_u64().map(|t| t as u16),
        Value::String(s) => oa_core::parse_time(s),
        _ => None,
    }
}

fn str_field<'a>(c: &'a Value, k: &str) -> Option<&'a str> {
    c.get(k).and_then(Value::as_str)
}

#[test]
fn golden_where_is() {
    let pack_path = common::repo_file("data/stardew/stardew.pack.sqlite");
    let golden_path = common::repo_file("data/stardew/golden/where_is.json");
    if !pack_path.exists() || !golden_path.exists() {
        assert!(
            !require(),
            "{} or {} is missing (set OA_ALLOW_MISSING_PACK=1 to skip)",
            pack_path.display(),
            golden_path.display()
        );
        println!(
            "skipped: pack not built ({} / {} missing)",
            pack_path.display(),
            golden_path.display()
        );
        return;
    }
    let pack = Pack::open(&pack_path).expect("open real pack");
    let text = std::fs::read_to_string(&golden_path).expect("read golden file");
    let doc: Value = serde_json::from_str(&text).expect("golden file is JSON");
    let cases = doc
        .get("cases")
        .unwrap_or(&doc)
        .as_array()
        .expect("golden: array of cases")
        .clone();
    assert!(!cases.is_empty(), "golden file has no cases");

    let mut failures = Vec::new();
    for (i, c) in cases.iter().enumerate() {
        let npc = str_field(c, "npc").unwrap_or_else(|| panic!("case {i}: missing npc"));
        let season = Season::parse(str_field(c, "season").unwrap_or_default())
            .unwrap_or_else(|| panic!("case {i}: bad season"));
        let day = c
            .get("day")
            .and_then(Value::as_u64)
            .unwrap_or_else(|| panic!("case {i}: bad day")) as u8;
        let time = c
            .get("time")
            .and_then(time_of)
            .unwrap_or_else(|| panic!("case {i}: bad time"));
        let weather = str_field(c, "weather")
            .map(|w| Weather::parse(w).unwrap_or_else(|| panic!("case {i}: bad weather")))
            .unwrap_or(Weather::Sun);
        let hearts = c.get("hearts").and_then(Value::as_u64).map(|h| h as u8);
        let year = c.get("year").and_then(Value::as_u64).map(|y| y as u32);
        let q = WhereIsQuery {
            season,
            day,
            time,
            weather,
            hearts,
            year,
        };
        let label = format!(
            "case {i} {:?}: {npc} {} {day} {time} {} hearts={hearts:?} year={year:?} ({})",
            str_field(c, "name").unwrap_or(""),
            season.as_str(),
            weather.as_str(),
            str_field(c, "source_url").unwrap_or("no source")
        );
        let got = match pack.where_is_with(npc, &q) {
            Ok(g) => g,
            Err(e) => {
                failures.push(format!("{label}: error {e}"));
                continue;
            }
        };
        let expect_loc = c.get("expect_location").filter(|v| !v.is_null());
        let expect_rule = str_field(c, "expect_rule");
        match (got, expect_loc) {
            (None, None) => {}
            (None, Some(l)) => failures.push(format!("{label}: expected {l}, got no location")),
            (Some(w), None) => failures.push(format!(
                "{label}: expected no location, got {}",
                w.location_id
            )),
            (Some(w), Some(l)) => {
                let l = l.as_str().unwrap_or_default();
                if !(l == w.location_id || l.eq_ignore_ascii_case(&w.location_name)) {
                    failures.push(format!(
                        "{label}: location {} ({}), expected {l} [rule {}]",
                        w.location_id, w.location_name, w.rule_id
                    ));
                }
                if let Some(r) = expect_rule {
                    if !(r == w.rule_id || r.eq_ignore_ascii_case(&w.rule_label)) {
                        failures.push(format!(
                            "{label}: rule {} ({}), expected {r}",
                            w.rule_id, w.rule_label
                        ));
                    }
                }
            }
        }
    }
    println!(
        "golden where_is: {} cases, {} failures",
        cases.len(),
        failures.len()
    );
    assert!(
        failures.is_empty(),
        "{} golden failures:\n{}",
        failures.len(),
        failures.join("\n")
    );
}
