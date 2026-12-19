//! (b) LLM output handling: malformed and schema-invalid JSON are rejected, valid accepted.

mod common;

use common::fixture;
use oa_pipeline::llm::{
    parse_schedule_output, DisabledLlm, LlmError, LlmExtractor, MockLlm, MAX_LLM_CONFIDENCE,
};
use oa_pipeline::validate::Schemas;

const URL: &str = "https://stardewvalleywiki.com/Abigail";
const AT: &str = "2026-12-18T12:00:00Z";

fn run(mock: &MockLlm, npc: &str) -> oa_pipeline::llm::LlmParse {
    let schemas = Schemas::embedded_stardew().unwrap();
    let raw = mock.extract_schedule(npc, "Abigail", "prose").unwrap();
    parse_schedule_output(&raw, npc, URL, AT, &schemas)
}

#[test]
fn malformed_json_is_rejected() {
    let out = run(
        &MockLlm::always(&fixture("llm/malformed.txt")),
        "npc:abigail",
    );
    assert!(out.accepted.is_empty());
    assert_eq!(out.rejected.len(), 1);
    assert!(
        out.rejected[0].1.contains("malformed JSON"),
        "{:?}",
        out.rejected
    );
}

#[test]
fn schema_invalid_json_is_rejected() {
    let out = run(
        &MockLlm::always(&fixture("llm/schema_invalid.json")),
        "npc:abigail",
    );
    assert!(out.accepted.is_empty());
    assert_eq!(out.rejected.len(), 1);
    assert_eq!(out.rejected[0].0, "npc:abigail/mon");
    assert!(
        out.rejected[0].1.contains("schema-invalid"),
        "{:?}",
        out.rejected
    );
}

#[test]
fn non_array_and_wrong_npc_are_rejected() {
    let out = run(
        &MockLlm::always(r#"{"id": "npc:abigail/mon"}"#),
        "npc:abigail",
    );
    assert!(out.accepted.is_empty());
    assert!(out.rejected[0].1.contains("not a JSON array"));
    // Valid rule, but for another NPC than the page's.
    let out = run(&MockLlm::always(&fixture("llm/valid.json")), "npc:emily");
    assert!(out.accepted.is_empty());
    assert!(out.rejected[0].1.contains("npc"));
}

#[test]
fn valid_json_is_accepted_with_llm_provenance() {
    let out = run(&MockLlm::always(&fixture("llm/valid.json")), "npc:abigail");
    assert!(out.rejected.is_empty(), "{:?}", out.rejected);
    assert_eq!(out.accepted.len(), 1);
    let r = &out.accepted[0];
    assert_eq!(r["source_type"], "llm_extracted");
    assert_eq!(r["source_url"], URL);
    assert_eq!(r["retrieved_at"], AT);
    // The canned output claimed 0.95; LLM facts are capped.
    assert!(r["confidence"].as_f64().unwrap() <= MAX_LLM_CONFIDENCE);
    // A fenced reply is accepted too.
    let fenced = format!("```json\n{}\n```", fixture("llm/valid.json"));
    assert_eq!(
        run(&MockLlm::always(&fenced), "npc:abigail").accepted.len(),
        1
    );
}

#[test]
fn mixed_array_rejects_only_bad_rules() {
    let raw = format!(
        "[{}, {{\"id\": \"npc:abigail/x\", \"npc\": \"npc:abigail\"}}]",
        fixture("llm/valid.json")
            .trim()
            .trim_start_matches('[')
            .trim_end_matches(']')
    );
    let out = run(&MockLlm::always(&raw), "npc:abigail");
    assert_eq!(out.accepted.len(), 1);
    assert_eq!(out.rejected.len(), 1);
}

#[test]
fn disabled_llm_reports_disabled() {
    assert_eq!(
        DisabledLlm.extract_schedule("npc:abigail", "Abigail", "x"),
        Err(LlmError::Disabled)
    );
}
