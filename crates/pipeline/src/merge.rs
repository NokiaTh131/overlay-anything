//! Merge validated candidate facts from all sources into one pack body.
//!
//! * Candidates arrive in source order (wiki_api, then LLM, then seed files in
//!   `seed::ordered_seed_files` order).
//! * Each candidate is schema-validated on its own; a bad one is rejected alone.
//! * Entities / schedule rules / festivals: first definition of an id wins;
//!   later ones are recorded as duplicates (with the fields that differ).
//! * Relations are deduplicated on (subject, predicate, object).
//! * Facts pointing at unknown entities (or festivals) are rejected so the
//!   result always passes `oa_core::pack::check_integrity`.

use crate::util::canon;
use crate::validate::{FactKind, Schemas};
use oa_core::{Entity, Festival, Relation, ScheduleRule};
use serde::Serialize;
use serde_json::Value;
use std::collections::{HashMap, HashSet};

#[derive(Debug, Clone, PartialEq)]
pub struct Candidate {
    pub kind: FactKind,
    pub value: Value,
    /// `wiki:<page>`, `llm:<page>`, `seed:<file>#<array>[i]`
    pub origin: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RejectCategory {
    /// Failed per-fact JSON Schema validation (or the typed model).
    Schema,
    /// References an entity / festival that is not in the merged pack.
    Dangling,
    /// LLM output that was malformed or invalid.
    Llm,
    /// A whole seed file could not be read.
    File,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Rejection {
    pub kind: String,
    pub key: Option<String>,
    pub origin: String,
    pub category: RejectCategory,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Duplicate {
    pub kind: String,
    pub key: String,
    pub kept_origin: String,
    pub dropped_origin: String,
    /// Top-level fields whose values differ (provenance included); empty = identical.
    pub differing_fields: Vec<String>,
}

#[derive(Debug, Default)]
pub struct Merged {
    pub entities: Vec<Entity>,
    pub relations: Vec<Relation>,
    pub schedules: Vec<ScheduleRule>,
    pub festivals: Vec<Festival>,
    /// origin of every kept fact, keyed by `(kind label, key)`.
    pub origins: HashMap<(String, String), String>,
    pub rejected: Vec<Rejection>,
    pub duplicates: Vec<Duplicate>,
}

/// Natural key of a fact value (best effort, for messages).
pub fn fact_key(kind: FactKind, v: &Value) -> Option<String> {
    let s = |k: &str| v.get(k).and_then(Value::as_str).map(str::to_owned);
    match kind {
        FactKind::Relation => Some(format!(
            "{} {} {}",
            s("subject")?,
            s("predicate")?,
            s("object")?
        )),
        _ => s("id"),
    }
}

fn differing_fields(a: &Value, b: &Value) -> Vec<String> {
    let (Some(a), Some(b)) = (a.as_object(), b.as_object()) else {
        return vec!["(value)".into()];
    };
    let mut keys: Vec<&String> = a.keys().chain(b.keys()).collect();
    keys.sort();
    keys.dedup();
    keys.into_iter()
        .filter(|k| a.get(*k) != b.get(*k))
        .cloned()
        .collect()
}

pub fn merge(candidates: Vec<Candidate>, schemas: &Schemas) -> Merged {
    let mut m = Merged::default();
    // key -> (index into vec, canonical value)
    let mut seen: HashMap<(FactKind, String), Value> = HashMap::new();

    for c in candidates {
        let key = fact_key(c.kind, &c.value);
        if let Err(errs) = schemas.validate_fact(c.kind, &c.value) {
            m.rejected.push(Rejection {
                kind: c.kind.label().into(),
                key,
                origin: c.origin,
                category: RejectCategory::Schema,
                reason: errs.join("; "),
            });
            continue;
        }
        let key = key.unwrap_or_default();
        let typed: Result<Value, String> = (|| {
            Ok(match c.kind {
                FactKind::Entity => canon(
                    &serde_json::from_value::<Entity>(c.value.clone())
                        .map_err(|e| e.to_string())?,
                ),
                FactKind::Relation => canon(
                    &serde_json::from_value::<Relation>(c.value.clone())
                        .map_err(|e| e.to_string())?,
                ),
                FactKind::Schedule => canon(
                    &serde_json::from_value::<ScheduleRule>(c.value.clone())
                        .map_err(|e| e.to_string())?,
                ),
                FactKind::Festival => canon(
                    &serde_json::from_value::<Festival>(c.value.clone())
                        .map_err(|e| e.to_string())?,
                ),
            })
        })();
        let canonical = match typed {
            Ok(v) => v,
            Err(e) => {
                m.rejected.push(Rejection {
                    kind: c.kind.label().into(),
                    key: Some(key),
                    origin: c.origin,
                    category: RejectCategory::Schema,
                    reason: format!("passes the schema but not the Rust model: {e}"),
                });
                continue;
            }
        };
        let label = c.kind.label().to_string();
        if let Some(kept) = seen.get(&(c.kind, key.clone())) {
            m.duplicates.push(Duplicate {
                kind: label.clone(),
                key: key.clone(),
                kept_origin: m
                    .origins
                    .get(&(label, key.clone()))
                    .cloned()
                    .unwrap_or_default(),
                dropped_origin: c.origin,
                differing_fields: differing_fields(kept, &canonical),
            });
            continue;
        }
        seen.insert((c.kind, key.clone()), canonical.clone());
        m.origins.insert((label, key), c.origin);
        // Unwraps are safe: `canonical` was produced from the typed value above.
        match c.kind {
            FactKind::Entity => m
                .entities
                .push(serde_json::from_value(canonical).expect("typed")),
            FactKind::Relation => m
                .relations
                .push(serde_json::from_value(canonical).expect("typed")),
            FactKind::Schedule => m
                .schedules
                .push(serde_json::from_value(canonical).expect("typed")),
            FactKind::Festival => m
                .festivals
                .push(serde_json::from_value(canonical).expect("typed")),
        }
    }
    drop_dangling(&mut m);
    m
}

/// Reject relations / schedules / festivals that reference unknown ids.
fn drop_dangling(m: &mut Merged) {
    let ids: HashSet<String> = m.entities.iter().map(|e| e.id.clone()).collect();
    let reject = |m_rej: &mut Vec<Rejection>,
                  origins: &HashMap<(String, String), String>,
                  kind: &str,
                  key: String,
                  reason: String| {
        let origin = origins
            .get(&(kind.to_string(), key.clone()))
            .cloned()
            .unwrap_or_default();
        m_rej.push(Rejection {
            kind: kind.into(),
            key: Some(key),
            origin,
            category: RejectCategory::Dangling,
            reason,
        });
    };

    let mut festivals = Vec::new();
    for f in std::mem::take(&mut m.festivals) {
        if ids.contains(&f.location) {
            festivals.push(f);
        } else {
            reject(
                &mut m.rejected,
                &m.origins,
                "festival",
                f.id.clone(),
                format!("unknown location {}", f.location),
            );
        }
    }
    m.festivals = festivals;
    let festival_ids: HashSet<String> = m.festivals.iter().map(|f| f.id.clone()).collect();

    let mut relations = Vec::new();
    for r in std::mem::take(&mut m.relations) {
        let missing: Vec<&String> = [&r.subject, &r.object]
            .into_iter()
            .filter(|x| !ids.contains(*x))
            .collect();
        if missing.is_empty() {
            relations.push(r);
        } else {
            let key = format!("{} {} {}", r.subject, r.predicate.as_str(), r.object);
            let list = missing
                .iter()
                .map(|s| s.as_str())
                .collect::<Vec<_>>()
                .join(", ");
            reject(
                &mut m.rejected,
                &m.origins,
                "relation",
                key,
                format!("unknown entity {list}"),
            );
        }
    }
    m.relations = relations;

    let mut schedules = Vec::new();
    for s in std::mem::take(&mut m.schedules) {
        let mut missing: Vec<String> = Vec::new();
        if !ids.contains(&s.npc) {
            missing.push(format!("npc {}", s.npc));
        }
        for e in &s.entries {
            if !ids.contains(&e.location) && !missing.contains(&format!("location {}", e.location))
            {
                missing.push(format!("location {}", e.location));
            }
        }
        if let Some(f) = &s.conditions.festival {
            if !festival_ids.contains(f) {
                missing.push(format!("festival {f}"));
            }
        }
        if missing.is_empty() {
            schedules.push(s);
        } else {
            reject(
                &mut m.rejected,
                &m.origins,
                "schedule",
                s.id.clone(),
                format!("unknown {}", missing.join(", ")),
            );
        }
    }
    m.schedules = schedules;
}
