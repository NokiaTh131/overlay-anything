//! LLM extraction of schedules from wiki prose.
//!
//! The trait returns *raw JSON text*; nothing an LLM says is trusted. Output is
//! parsed, provenance is forced to `llm_extracted` with confidence <= 0.6, and
//! every rule is validated against the JSON Schema. Malformed JSON and
//! schema-invalid rules are rejected and logged in the review report.
//!
//! No real client ships yet (no API key in the build environment):
//! [`DisabledLlm`] makes the build skip prose and list those pages under
//! "skipped (no LLM)"; [`MockLlm`] is for tests.

use crate::validate::{FactKind, Schemas};
use serde_json::Value;
use std::collections::HashMap;

/// Highest confidence an LLM-extracted fact may carry.
pub const MAX_LLM_CONFIDENCE: f64 = 0.6;

#[derive(Debug, Clone, PartialEq)]
pub enum LlmError {
    /// No LLM configured; the caller should skip prose extraction.
    Disabled,
    /// The backend failed (network, quota...).
    Backend(String),
}

impl std::fmt::Display for LlmError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Disabled => write!(f, "LLM extraction disabled"),
            Self::Backend(m) => write!(f, "LLM backend error: {m}"),
        }
    }
}
impl std::error::Error for LlmError {}

pub trait LlmExtractor {
    /// Return a JSON array of schedule rules in the seed/candidate format
    /// (`docs/seed-format.md`, without provenance) for `npc_id`.
    fn extract_schedule(
        &self,
        npc_id: &str,
        page_title: &str,
        prose: &str,
    ) -> Result<String, LlmError>;
}

/// Always disabled.
pub struct DisabledLlm;

impl LlmExtractor for DisabledLlm {
    fn extract_schedule(&self, _: &str, _: &str, _: &str) -> Result<String, LlmError> {
        Err(LlmError::Disabled)
    }
}

/// Canned responses keyed by page title (or `default`), for tests.
#[derive(Default)]
pub struct MockLlm {
    pub by_page: HashMap<String, String>,
    pub default: Option<String>,
}

impl MockLlm {
    pub fn always(response: &str) -> Self {
        MockLlm {
            by_page: HashMap::new(),
            default: Some(response.to_string()),
        }
    }
}

impl LlmExtractor for MockLlm {
    fn extract_schedule(
        &self,
        _npc_id: &str,
        page_title: &str,
        _prose: &str,
    ) -> Result<String, LlmError> {
        self.by_page
            .get(page_title)
            .or(self.default.as_ref())
            .cloned()
            .ok_or_else(|| LlmError::Backend(format!("no canned response for {page_title}")))
    }
}

/// The prompt a real client should send (kept here so the contract is in one place).
pub fn schedule_prompt(npc_id: &str, page_title: &str, prose: &str) -> String {
    format!(
        "Extract the schedule of {npc_id} from the Stardew Valley Wiki page \"{page_title}\".\n\
         Reply with ONLY a JSON array of schedule rules, each an object with keys \
         id (\"{npc_id}/<game schedule key in lower case>\"), npc (\"{npc_id}\"), priority \
         (tiers in docs/seed-format.md), label, conditions (optional) and entries \
         ([{{\"time\": HHMM, \"location\": \"location:<slug>\", \"note\": \"...\"}}]). \
         Do not invent locations or times that the text does not state.\n\n{prose}"
    )
}

/// Outcome of parsing one LLM response.
#[derive(Debug, Default)]
pub struct LlmParse {
    /// Schema-valid rules with provenance filled in.
    pub accepted: Vec<Value>,
    /// (rule id or index, reason)
    pub rejected: Vec<(String, String)>,
}

/// Remove one surrounding Markdown code fence (```json ... ```), if present.
fn strip_fence(raw: &str) -> &str {
    let t = raw.trim();
    if let Some(rest) = t.strip_prefix("```") {
        let rest = rest.split_once('\n').map(|(_, r)| r).unwrap_or("");
        if let Some(inner) = rest.trim_end().strip_suffix("```") {
            return inner.trim();
        }
    }
    t
}

/// Parse and validate raw LLM output for `npc_id`.
///
/// * Not JSON / not an array -> everything rejected with one reason.
/// * Each element: provenance forced (`llm_extracted`, `source_url`,
///   `retrieved_at`, confidence = min(given, 0.6)), `page` dropped, then
///   schema-validated; wrong `npc` is rejected too.
pub fn parse_schedule_output(
    raw: &str,
    npc_id: &str,
    source_url: &str,
    retrieved_at: &str,
    schemas: &Schemas,
) -> LlmParse {
    let mut out = LlmParse::default();
    let v: Value = match serde_json::from_str(strip_fence(raw)) {
        Ok(v) => v,
        Err(e) => {
            out.rejected.push((
                format!("{npc_id} (whole response)"),
                format!("malformed JSON from LLM: {e}"),
            ));
            return out;
        }
    };
    let Some(items) = v.as_array() else {
        out.rejected.push((
            format!("{npc_id} (whole response)"),
            "LLM output is not a JSON array".into(),
        ));
        return out;
    };
    for (i, item) in items.iter().enumerate() {
        let label = item
            .get("id")
            .and_then(Value::as_str)
            .map(str::to_owned)
            .unwrap_or_else(|| format!("{npc_id} rule #{i}"));
        let Some(obj) = item.as_object() else {
            out.rejected
                .push((label, "rule is not a JSON object".into()));
            continue;
        };
        let mut obj = obj.clone();
        obj.remove("page");
        let conf = obj
            .get("confidence")
            .and_then(Value::as_f64)
            .unwrap_or(MAX_LLM_CONFIDENCE)
            .clamp(0.0, MAX_LLM_CONFIDENCE);
        obj.insert("source_type".into(), Value::from("llm_extracted"));
        obj.insert("source_url".into(), Value::from(source_url));
        obj.insert("retrieved_at".into(), Value::from(retrieved_at));
        obj.insert("confidence".into(), Value::from(conf));
        let rule = Value::Object(obj);
        if rule.get("npc").and_then(Value::as_str) != Some(npc_id) {
            out.rejected
                .push((label, format!("rule npc is not {npc_id}")));
            continue;
        }
        match schemas.validate_fact(FactKind::Schedule, &rule) {
            Ok(()) => out.accepted.push(rule),
            Err(errs) => out.rejected.push((
                label,
                format!("schema-invalid LLM output: {}", errs.join("; ")),
            )),
        }
    }
    out
}
