//! (e) Seed / candidate file expansion.

mod common;

use common::temp_dir;
use oa_pipeline::seed::{expand_fact, expand_seed_text, load_seed_dir, ordered_seed_files};
use oa_pipeline::validate::FactKind;
use serde_json::json;

#[test]
fn page_becomes_source_url_and_defaults_fill_in() {
    let defaults = json!({
        "source_type": "llm_extracted", "retrieved_at": "2026-12-19T00:00:00Z",
        "confidence": 0.7, "wiki_base": "https://stardewvalleywiki.com/"
    });
    let d = defaults.as_object().unwrap();
    let f = expand_fact(
        &json!({ "id": "location:linus_tent", "page": "Linus' Tent", "confidence": 0.5 }),
        d,
    );
    assert_eq!(
        f,
        json!({
            "id": "location:linus_tent",
            "source_url": "https://stardewvalleywiki.com/Linus'_Tent",
            "source_type": "llm_extracted",
            "retrieved_at": "2026-12-19T00:00:00Z",
            "confidence": 0.5
        })
    );
    // Anchors survive; explicit source_url / source_type win over page / defaults.
    let f = expand_fact(&json!({ "page": "Abigail#Schedule" }), d);
    assert_eq!(
        f["source_url"],
        "https://stardewvalleywiki.com/Abigail#Schedule"
    );
    let f = expand_fact(
        &json!({ "page": "X", "source_url": "https://example.org/y", "source_type": "game_data" }),
        d,
    );
    assert_eq!(f["source_url"], "https://example.org/y");
    assert_eq!(f["source_type"], "game_data");
    assert!(f.get("page").is_none());
    // Default wiki base when the file gives none.
    let f = expand_fact(&json!({ "page": "Egg Festival" }), &serde_json::Map::new());
    assert_eq!(
        f["source_url"],
        "https://stardewvalleywiki.com/Egg_Festival"
    );
}

#[test]
fn file_expansion_tags_kind_and_origin() {
    let text = r#"{
      "defaults": { "source_type": "wiki_api", "retrieved_at": "2026-12-19T00:00:00Z", "confidence": 0.8 },
      "entities": [ { "id": "npc:a", "kind": "npc", "name": "A", "page": "A", "ext": { "marriageable": false } } ],
      "relations": [ { "subject": "npc:a", "predicate": "lives_at", "object": "location:b", "page": "A" } ],
      "festivals": []
    }"#;
    let facts = expand_seed_text("npcs.json", text).unwrap();
    assert_eq!(facts.len(), 2);
    assert_eq!(facts[0].kind, FactKind::Entity);
    assert_eq!(facts[0].origin, "seed:npcs.json#entities[0]");
    assert_eq!(facts[1].kind, FactKind::Relation);
    assert_eq!(facts[1].value["confidence"], 0.8);
    assert!(expand_seed_text("x.json", "[1,2]").is_err());
    assert!(expand_seed_text("x.json", "{ nope")
        .unwrap_err()
        .contains("malformed JSON"));
}

#[test]
fn merge_order_and_bad_files() {
    let dir = temp_dir("seed-order");
    for n in [
        "zeta.json",
        "npcs_b.json",
        "items_tools.json",
        "items.json",
        "locations.json",
        "npcs.json",
        "festivals.json",
    ] {
        std::fs::write(dir.join(n), "{}").unwrap();
    }
    std::fs::write(dir.join("notes.txt"), "ignored").unwrap();
    std::fs::write(dir.join("zeta.json"), "{ broken").unwrap();
    let names: Vec<String> = ordered_seed_files(&dir)
        .unwrap()
        .iter()
        .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
        .collect();
    assert_eq!(
        names,
        [
            "locations.json",
            "items.json",
            "items_tools.json",
            "npcs.json",
            "npcs_b.json",
            "festivals.json",
            "zeta.json"
        ]
    );
    let set = load_seed_dir(&dir).unwrap();
    assert_eq!(set.file_errors.len(), 1);
    assert_eq!(set.file_errors[0].file, "zeta.json");
    // A missing seed dir is just empty.
    assert!(load_seed_dir(&dir.join("nope")).unwrap().facts.is_empty());
}
