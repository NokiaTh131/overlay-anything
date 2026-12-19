//! (f) Full builds: the real seed files, the wiki cache + LLM paths, and the
//! build -> approve -> compile -> rebuild review flow.

mod common;

use common::{fixture, json_eq, repo_root, temp_dir, write_cache};
use oa_core::PackDoc;
use oa_pipeline::build::{build, BuildConfig, Layout};
use oa_pipeline::cli::run;
use oa_pipeline::llm::{DisabledLlm, LlmExtractor, MockLlm};
use oa_pipeline::merge::RejectCategory;
use oa_pipeline::util::canon;
use oa_pipeline::validate::Schemas;
use serde_json::{json, Value};
use std::path::Path;

fn config<'a>(layout: &Layout, schemas: &'a Schemas, llm: &'a dyn LlmExtractor) -> BuildConfig<'a> {
    let mut c = BuildConfig::from_layout(layout, schemas, llm);
    c.generated_at = "2026-12-19T00:00:00Z".into();
    c
}

/// Runs over whatever `data/stardew/seed/*.json` exists (other contributors edit
/// them), reading the repo read-only and writing only into a temp dir.
#[test]
fn real_seed_files_have_no_schema_rejections() {
    let repo = repo_root();
    let tmp = temp_dir("build-seeds");
    let schemas = Schemas::for_game(Some(&repo.join("schema")), "stardew").unwrap();
    let llm = DisabledLlm;
    let layout = Layout::new(&repo, "stardew");
    let mut cfg = config(&layout, &schemas, &llm);
    cfg.cache_dir = tmp.join("empty-cache");
    cfg.staging_dir = tmp.join("staging");
    cfg.approved_pack = tmp.join("no-approved-pack.json");
    let out = build(&cfg).unwrap_or_else(|e| panic!("build failed: {e}"));

    let schema_rejections: Vec<String> = out
        .report
        .rejected
        .iter()
        .filter(|r| {
            r.origin.starts_with("seed:")
                && matches!(r.category, RejectCategory::Schema | RejectCategory::File)
        })
        .map(|r| format!("{} {:?}: {}", r.origin, r.key, r.reason))
        .collect();
    assert!(
        schema_rejections.is_empty(),
        "seed facts rejected by the schema:\n{}",
        schema_rejections.join("\n")
    );

    // The staging pack is valid, integral and round-trips through PackDoc.
    let text = std::fs::read_to_string(&out.pack_path).unwrap();
    let v: Value = serde_json::from_str(&text).unwrap();
    schemas.validate_pack(&v).unwrap();
    let doc: PackDoc = serde_json::from_value(v.clone()).unwrap();
    assert!(json_eq(&canon(&doc), &v));
    oa_core::pack::check_integrity(&doc).unwrap();
    assert_eq!(doc.review_status, "unreviewed");
    assert!(out.report_md.is_file() && out.report_json.is_file());
    eprintln!(
        "seed build: {} entities, {} relations, {} schedules, {} festivals, {} rejected (non-schema), {} duplicates",
        doc.entities.len(),
        doc.relations.len(),
        doc.schedules.len(),
        doc.festivals.len(),
        out.report.rejected.len(),
        out.report.duplicates.len()
    );
}

const DEFAULTS: &str = r#""defaults": { "source_type": "llm_extracted", "retrieved_at": "2026-12-19T00:00:00Z", "confidence": 0.7 }"#;

/// A small self-contained repo: schema copy, scope, two seed files, wiki cache.
fn mini_repo(name: &str) -> std::path::PathBuf {
    let root = temp_dir(name);
    std::fs::create_dir_all(root.join("schema")).unwrap();
    for f in ["base.schema.json", "stardew.schema.json"] {
        std::fs::copy(
            repo_root().join("schema").join(f),
            root.join("schema").join(f),
        )
        .unwrap();
    }
    let data = root.join("data/stardew");
    std::fs::create_dir_all(data.join("seed")).unwrap();
    std::fs::write(
        data.join("scope.json"),
        r#"{ "npcs": ["Abigail", "Emily"], "items": ["Parsnip"], "shops": ["Fish Shop"], "festivals": [] }"#,
    )
    .unwrap();
    write_seed(&root, 120);
    std::fs::write(
        data.join("seed/npcs.json"),
        format!(
            r#"{{ {DEFAULTS},
          "entities": [
            {{ "id": "npc:abigail", "kind": "npc", "name": "Abigail", "page": "Abigail", "ext": {{ "marriageable": true }} }},
            {{ "id": "npc:broken", "kind": "npc", "name": "Broken", "page": "Broken" }}
          ],
          "relations": [
            {{ "subject": "npc:abigail", "predicate": "lives_at", "object": "location:pierres_general_store", "page": "Abigail" }},
            {{ "subject": "npc:abigail", "predicate": "lives_at", "object": "location:pierres_general_store", "page": "Abigail" }},
            {{ "subject": "npc:abigail", "predicate": "gift_loves", "object": "item:nowhere", "page": "Abigail" }},
            {{ "subject": "npc:abigail", "predicate": "gift_likes", "object": "item:parsnip", "page": "Abigail" }}
          ]
        }}"#
        ),
    )
    .unwrap();
    let cache = root.join("cache/wiki");
    write_cache(&cache, "Abigail", &fixture("wiki/Abigail.wikitext"));
    write_cache(&cache, "Parsnip", &fixture("wiki/Parsnip.wikitext"));
    write_cache(&cache, "Fish Shop", "Willy's shop.");
    root
}

fn write_seed(root: &Path, parsnip_price: u32) {
    std::fs::write(
        root.join("data/stardew/seed/locations.json"),
        format!(
            r#"{{ {DEFAULTS},
          "entities": [
            {{ "id": "location:pierres_general_store", "kind": "location", "name": "Pierre's General Store", "page": "Pierre's_General_Store" }},
            {{ "id": "location:pelican_town", "kind": "location", "name": "Pelican Town", "page": "Pelican_Town" }},
            {{ "id": "item:pufferfish", "kind": "item", "name": "Pufferfish", "page": "Pufferfish", "ext": {{ "category": "fish" }} }},
            {{ "id": "item:parsnip", "kind": "item", "name": "Parsnip", "page": "Parsnip", "ext": {{ "category": "crop", "sell_price": {parsnip_price} }} }}
          ]
        }}"#
        ),
    )
    .unwrap();
}

#[test]
fn wiki_and_seed_merge_with_llm_disabled() {
    let root = mini_repo("build-mini");
    let schemas = Schemas::for_game(Some(&root.join("schema")), "stardew").unwrap();
    let llm = DisabledLlm;
    let out = build(&config(&Layout::new(&root, "stardew"), &schemas, &llm)).unwrap();
    let r = &out.report;

    // Wiki facts come first: the wiki Abigail wins over the seed one.
    let abigail = out
        .pack
        .entities
        .iter()
        .find(|e| e.id == "npc:abigail")
        .unwrap();
    assert_eq!(abigail.provenance.source_type.as_str(), "wiki_api");
    assert_eq!(
        abigail.provenance.source_url,
        "https://stardewvalleywiki.com/Abigail"
    );
    assert_eq!(abigail.provenance.retrieved_at, "2026-12-18T12:00:00Z");
    assert!((abigail.provenance.confidence - 0.9).abs() < 1e-6);
    let dup = r
        .duplicates
        .iter()
        .find(|d| d.key == "npc:abigail")
        .unwrap();
    assert!(
        dup.kept_origin.starts_with("wiki:") && dup.dropped_origin.starts_with("seed:npcs.json")
    );
    // Parsnip: wiki first, seed duplicate noted.
    assert!(r.duplicates.iter().any(|d| d.key == "item:parsnip"));
    // Relation dedup on (subject, predicate, object).
    assert_eq!(
        out.pack
            .relations
            .iter()
            .filter(|x| x.predicate.as_str() == "lives_at")
            .count(),
        1
    );
    assert!(r.duplicates.iter().any(|d| d.kind == "relation"));
    // Bad seed fact rejected alone (npc without ext).
    assert!(r
        .rejected
        .iter()
        .any(|x| x.key.as_deref() == Some("npc:broken") && x.category == RejectCategory::Schema));
    // Dangling references rejected: gifts to unknown items, the wiki schedule's fine.
    assert!(r.rejected.iter().any(|x| x.key.as_deref()
        == Some("npc:abigail gift_loves item:nowhere")
        && x.category == RejectCategory::Dangling));
    assert!(out
        .pack
        .relations
        .iter()
        .any(|x| x.object == "item:pufferfish"));
    assert!(out
        .pack
        .schedules
        .iter()
        .any(|s| s.id == "npc:abigail/spring_mon"));
    // The wiki lists Abigail's gifts, so the seed's extra gift is dropped.
    assert!(!out
        .pack
        .relations
        .iter()
        .any(|x| x.subject == "npc:abigail" && x.object == "item:parsnip"));
    assert!(r.notes.iter().any(|n| n.contains("non-wiki gift")));
    // Skips: Emily not cached, Abigail's schedule prose (no LLM), Fish Shop has no extractor.
    let cat = |c: &str, p: &str| r.skipped.iter().any(|s| s.category == c && s.page == p);
    assert!(cat("not in wiki cache", "Emily"));
    assert!(cat("skipped (no LLM)", "Abigail"));
    assert!(cat("no extractor yet", "Fish Shop"));
    let md = std::fs::read_to_string(&out.report_md).unwrap();
    assert!(md.contains("### skipped (no LLM)"));
    assert!(md.contains("## Rejected"));
}

#[test]
fn llm_output_is_validated_in_the_build() {
    let root = mini_repo("build-llm");
    let schemas = Schemas::for_game(Some(&root.join("schema")), "stardew").unwrap();
    let layout = Layout::new(&root, "stardew");

    let good = MockLlm::always(&fixture("llm/valid.json"));
    let out = build(&config(&layout, &schemas, &good)).unwrap();
    let rule = out
        .pack
        .schedules
        .iter()
        .find(|s| s.id == "npc:abigail/marriage_mon")
        .unwrap();
    assert_eq!(rule.provenance.source_type.as_str(), "llm_extracted");
    assert!(rule.provenance.confidence <= 0.6);

    for bad in ["llm/malformed.txt", "llm/schema_invalid.json"] {
        let llm = MockLlm::always(&fixture(bad));
        let out = build(&config(&layout, &schemas, &llm)).unwrap();
        assert!(out
            .pack
            .schedules
            .iter()
            .all(|s| s.provenance.source_type.as_str() != "llm_extracted"));
        let rej: Vec<_> = out
            .report
            .rejected
            .iter()
            .filter(|x| x.category == RejectCategory::Llm)
            .collect();
        assert_eq!(rej.len(), 1, "{bad}: {rej:?}");
        assert_eq!(rej[0].origin, "llm:Abigail");
    }
}

fn argv(root: &Path, rest: &[&str]) -> Vec<String> {
    let mut v = vec!["--root".to_string(), root.to_string_lossy().into_owned()];
    v.extend(rest.iter().map(|s| s.to_string()));
    v
}

#[test]
fn build_approve_compile_rebuild_flow() {
    let root = mini_repo("flow");
    assert_eq!(run(&argv(&root, &["build", "--game", "stardew"])), 0);
    let staging = root.join("staging/stardew/pack.json");
    assert!(staging.is_file());
    let sqlite = root.join("out/pack.sqlite");
    std::fs::create_dir_all(root.join("out")).unwrap();

    // Unreviewed packs don't compile without the flag; validate works on them.
    let s = staging.to_string_lossy().into_owned();
    let q = sqlite.to_string_lossy().into_owned();
    assert_eq!(
        run(&argv(&root, &["compile", "--input", &s, "--out", &q])),
        1
    );
    assert!(!sqlite.exists());
    assert_eq!(run(&argv(&root, &["validate", &s])), 0);
    assert_eq!(
        run(&argv(
            &root,
            &["compile", "--input", &s, "--out", &q, "--allow-unreviewed"]
        )),
        0
    );
    assert!(sqlite.is_file());

    // Approve refuses without a reviewer, then works.
    assert_eq!(run(&argv(&root, &["approve", "--game", "stardew"])), 2);
    assert_eq!(
        run(&argv(
            &root,
            &["approve", "--game", "stardew", "--reviewer", ""]
        )),
        2
    );
    let approved = root.join("data/stardew/pack.json");
    assert!(!approved.exists());
    assert_eq!(
        run(&argv(
            &root,
            &["approve", "--game", "stardew", "--reviewer", "tester"]
        )),
        0
    );
    let v: Value = serde_json::from_str(&std::fs::read_to_string(&approved).unwrap()).unwrap();
    assert_eq!(v["review_status"], "approved");
    let log = std::fs::read_to_string(root.join("data/stardew/approvals.jsonl")).unwrap();
    assert!(log.contains("\"reviewer\":\"tester\""));
    let a = approved.to_string_lossy().into_owned();
    std::fs::remove_file(&sqlite).unwrap();
    assert_eq!(
        run(&argv(&root, &["compile", "--input", &a, "--out", &q])),
        0
    );
    let conn = rusqlite::Connection::open(&sqlite).unwrap();
    let status: String = conn
        .query_row(
            "SELECT value FROM meta WHERE key = 'review_status'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(status, "approved");

    // Rebuild after a seed change: the diff shows field-level changes and removals.
    write_seed(&root, 120);
    let locs = root.join("data/stardew/seed/locations.json");
    let mut seed: Value = serde_json::from_str(&std::fs::read_to_string(&locs).unwrap()).unwrap();
    seed["entities"][0]["name"] = json!("Pierre's Shop");
    seed["entities"].as_array_mut().unwrap().remove(1); // drop Pelican Town
    std::fs::write(&locs, seed.to_string()).unwrap();
    let schemas = Schemas::for_game(Some(&root.join("schema")), "stardew").unwrap();
    let llm = DisabledLlm;
    let out = build(&config(&Layout::new(&root, "stardew"), &schemas, &llm)).unwrap();
    let r = &out.report;
    assert!(r.compared_with.is_some());
    let ch = r
        .changed
        .iter()
        .find(|c| c.key == "location:pierres_general_store")
        .unwrap();
    assert_eq!(ch.fields.len(), 1);
    assert_eq!(ch.fields[0].path, "name");
    assert_eq!(ch.fields[0].before, json!("Pierre's General Store"));
    assert_eq!(ch.fields[0].after, json!("Pierre's Shop"));
    assert!(r.removed.iter().any(|x| x.key == "location:pelican_town"));
    assert!(r.added.is_empty(), "{:?}", r.added);
    // The approved pack is untouched by a build.
    let still: Value = serde_json::from_str(&std::fs::read_to_string(&approved).unwrap()).unwrap();
    assert_eq!(still, v);
}

#[test]
fn usage_errors() {
    let root = temp_dir("usage");
    assert_eq!(run(&argv(&root, &[])), 2);
    assert_eq!(run(&argv(&root, &["frobnicate"])), 2);
    assert_eq!(run(&argv(&root, &["build"])), 2);
    assert_eq!(run(&argv(&root, &["validate"])), 2);
    assert_eq!(
        run(&argv(&root, &["validate", "/nonexistent/pack.json"])),
        1
    );
}
