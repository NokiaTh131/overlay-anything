//! Diff the staged pack against the approved one and write the review report.
//! Nothing is auto-approved: the report is for a human, who then runs `approve`.

use crate::merge::{Duplicate, Rejection};
use crate::util::canon;
use oa_core::PackDoc;
use serde::Serialize;
use serde_json::Value;
use std::collections::BTreeMap;

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct FactRef {
    pub kind: String,
    pub key: String,
    pub source_type: String,
    pub source_url: String,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct FieldChange {
    /// Dotted path, e.g. `ext.birthday.day`.
    pub path: String,
    pub before: Value,
    pub after: Value,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Changed {
    pub kind: String,
    pub key: String,
    pub fields: Vec<FieldChange>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Skipped {
    pub category: String,
    pub page: String,
    pub detail: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Diff {
    pub added: Vec<FactRef>,
    pub changed: Vec<Changed>,
    pub removed: Vec<FactRef>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Summary {
    pub entities: usize,
    pub relations: usize,
    pub schedules: usize,
    pub festivals: usize,
    pub added: usize,
    pub changed: usize,
    pub removed: usize,
    pub rejected: usize,
    pub duplicates: usize,
    pub skipped: usize,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Report {
    pub game: String,
    pub generated_at: String,
    pub review_status: String,
    /// Path of the approved pack compared against (None = first build).
    pub compared_with: Option<String>,
    pub summary: Summary,
    pub added: Vec<FactRef>,
    pub changed: Vec<Changed>,
    pub removed: Vec<FactRef>,
    pub rejected: Vec<Rejection>,
    pub duplicates: Vec<Duplicate>,
    pub skipped: Vec<Skipped>,
    pub notes: Vec<String>,
}

/// Every fact of a pack as `(kind, key) -> canonical JSON`.
pub fn index(doc: &PackDoc) -> BTreeMap<(String, String), Value> {
    let mut m = BTreeMap::new();
    for e in &doc.entities {
        m.insert(("entity".into(), e.id.clone()), canon(e));
    }
    for r in &doc.relations {
        m.insert(
            (
                "relation".into(),
                format!("{} {} {}", r.subject, r.predicate.as_str(), r.object),
            ),
            canon(r),
        );
    }
    for s in &doc.schedules {
        m.insert(("schedule".into(), s.id.clone()), canon(s));
    }
    for f in &doc.festivals {
        m.insert(("festival".into(), f.id.clone()), canon(f));
    }
    m
}

fn fact_ref(kind: &str, key: &str, v: &Value) -> FactRef {
    FactRef {
        kind: kind.into(),
        key: key.into(),
        source_type: v["source_type"].as_str().unwrap_or("").into(),
        source_url: v["source_url"].as_str().unwrap_or("").into(),
    }
}

/// Field-level differences. `retrieved_at` is ignored (a re-fetch alone is not a change).
pub fn field_changes(before: &Value, after: &Value) -> Vec<FieldChange> {
    let mut out = Vec::new();
    walk_diff("", before, after, &mut out);
    out
}

fn walk_diff(path: &str, a: &Value, b: &Value, out: &mut Vec<FieldChange>) {
    match (a, b) {
        (Value::Object(x), Value::Object(y)) => {
            let mut keys: Vec<&String> = x.keys().chain(y.keys()).collect();
            keys.sort();
            keys.dedup();
            for k in keys {
                if path.is_empty() && k == "retrieved_at" {
                    continue;
                }
                let p = if path.is_empty() {
                    k.clone()
                } else {
                    format!("{path}.{k}")
                };
                let av = x.get(k).unwrap_or(&Value::Null);
                let bv = y.get(k).unwrap_or(&Value::Null);
                if av != bv {
                    walk_diff(&p, av, bv, out);
                }
            }
        }
        _ => {
            if a != b {
                out.push(FieldChange {
                    path: path.to_string(),
                    before: a.clone(),
                    after: b.clone(),
                });
            }
        }
    }
}

pub fn diff(old: Option<&PackDoc>, new: &PackDoc) -> Diff {
    let empty = BTreeMap::new();
    let old_ix = old.map(index).unwrap_or(empty);
    let new_ix = index(new);
    let mut d = Diff::default();
    for ((kind, key), v) in &new_ix {
        match old_ix.get(&(kind.clone(), key.clone())) {
            None => d.added.push(fact_ref(kind, key, v)),
            Some(o) => {
                let fields = field_changes(o, v);
                if !fields.is_empty() {
                    d.changed.push(Changed {
                        kind: kind.clone(),
                        key: key.clone(),
                        fields,
                    });
                }
            }
        }
    }
    for ((kind, key), v) in &old_ix {
        if !new_ix.contains_key(&(kind.clone(), key.clone())) {
            d.removed.push(fact_ref(kind, key, v));
        }
    }
    d
}

fn short(v: &Value) -> String {
    let s = v.to_string();
    let s = s.replace('|', "\\|");
    if s.chars().count() > 120 {
        format!("{}…", s.chars().take(119).collect::<String>())
    } else {
        s
    }
}

fn md_escape(s: &str) -> String {
    s.replace('|', "\\|").replace('\n', " ")
}

impl Report {
    pub fn to_markdown(&self) -> String {
        let s = &self.summary;
        let mut o = String::new();
        o.push_str(&format!("# Review report: {}\n\n", self.game));
        o.push_str(&format!(
            "Generated {} — staging pack is **{}**. Nothing is approved until a human runs \
             `oa-pipeline approve --game {} --reviewer <name>`.\n\n",
            self.generated_at, self.review_status, self.game
        ));
        match &self.compared_with {
            Some(p) => o.push_str(&format!("Compared with the approved pack `{p}`.\n\n")),
            None => o.push_str("No approved pack yet: everything is new.\n\n"),
        }
        o.push_str("| | count |\n|---|---|\n");
        for (k, v) in [
            ("entities", s.entities),
            ("relations", s.relations),
            ("schedule rules", s.schedules),
            ("festivals", s.festivals),
            ("added", s.added),
            ("changed", s.changed),
            ("removed", s.removed),
            ("rejected", s.rejected),
            ("duplicates", s.duplicates),
            ("skipped", s.skipped),
        ] {
            o.push_str(&format!("| {k} | {v} |\n"));
        }

        o.push_str(&format!("\n## Added ({})\n\n", self.added.len()));
        if !self.added.is_empty() {
            o.push_str("| kind | key | source |\n|---|---|---|\n");
            for a in &self.added {
                o.push_str(&format!(
                    "| {} | `{}` | {} {} |\n",
                    a.kind,
                    md_escape(&a.key),
                    a.source_type,
                    a.source_url
                ));
            }
        }

        o.push_str(&format!("\n## Changed ({})\n\n", self.changed.len()));
        for c in &self.changed {
            o.push_str(&format!(
                "### {} `{}`\n\n| field | before | after |\n|---|---|---|\n",
                c.kind,
                md_escape(&c.key)
            ));
            for f in &c.fields {
                o.push_str(&format!(
                    "| `{}` | {} | {} |\n",
                    f.path,
                    short(&f.before),
                    short(&f.after)
                ));
            }
            o.push('\n');
        }

        o.push_str(&format!("\n## Removed ({})\n\n", self.removed.len()));
        for r in &self.removed {
            o.push_str(&format!(
                "- {} `{}` ({})\n",
                r.kind,
                md_escape(&r.key),
                r.source_type
            ));
        }

        o.push_str(&format!("\n## Rejected ({})\n\n", self.rejected.len()));
        if !self.rejected.is_empty() {
            o.push_str("| kind | key | origin | category | reason |\n|---|---|---|---|---|\n");
            for r in &self.rejected {
                o.push_str(&format!(
                    "| {} | `{}` | {} | {:?} | {} |\n",
                    r.kind,
                    md_escape(r.key.as_deref().unwrap_or("?")),
                    md_escape(&r.origin),
                    r.category,
                    md_escape(&r.reason)
                ));
            }
        }

        o.push_str(&format!("\n## Duplicates ({})\n\n", self.duplicates.len()));
        o.push_str("First definition wins.\n\n");
        for d in &self.duplicates {
            let diff = if d.differing_fields.is_empty() {
                "identical".to_string()
            } else {
                format!("differs in {}", d.differing_fields.join(", "))
            };
            o.push_str(&format!(
                "- {} `{}`: kept {}, dropped {} ({diff})\n",
                d.kind,
                md_escape(&d.key),
                d.kept_origin,
                d.dropped_origin
            ));
        }

        o.push_str(&format!("\n## Skipped ({})\n\n", self.skipped.len()));
        let mut cats: Vec<&str> = self.skipped.iter().map(|s| s.category.as_str()).collect();
        cats.sort();
        cats.dedup();
        for cat in cats {
            o.push_str(&format!("### {cat}\n\n"));
            for sk in self.skipped.iter().filter(|s| s.category == cat) {
                o.push_str(&format!("- {}: {}\n", sk.page, md_escape(&sk.detail)));
            }
            o.push('\n');
        }

        if !self.notes.is_empty() {
            o.push_str(&format!("\n## Notes ({})\n\n", self.notes.len()));
            for n in &self.notes {
                o.push_str(&format!("- {}\n", md_escape(n)));
            }
        }
        o
    }
}
