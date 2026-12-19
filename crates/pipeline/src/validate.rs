//! JSON Schema validation (the schema files are the source of truth).
//!
//! `base.schema.json` and the game schema are registered by their `$id`, so the
//! game schema's relative `$ref: "base.schema.json"` resolves offline.
//! Facts are validated one by one (so one bad fact is rejected alone) against
//! `allOf [base#/$defs/<def>, game#/$defs/<def> if present]`; the assembled
//! pack is then validated as a whole against the game schema.

use serde_json::{json, Value};
use std::path::Path;

pub const BASE_ID: &str = "https://overlay-anything.local/schema/base.schema.json";

const EMBEDDED_BASE: &str = include_str!("../../../schema/base.schema.json");
const EMBEDDED_STARDEW: &str = include_str!("../../../schema/stardew.schema.json");

/// Kinds of fact a pack holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum FactKind {
    Entity,
    Relation,
    Schedule,
    Festival,
}

impl FactKind {
    pub const ALL: [FactKind; 4] = [Self::Entity, Self::Relation, Self::Schedule, Self::Festival];
    /// `$defs` name in the schemas.
    pub fn def_name(self) -> &'static str {
        match self {
            Self::Entity => "entity",
            Self::Relation => "relation",
            Self::Schedule => "schedule_rule",
            Self::Festival => "festival",
        }
    }
    /// Key of the array in a pack / seed file.
    pub fn array_key(self) -> &'static str {
        match self {
            Self::Entity => "entities",
            Self::Relation => "relations",
            Self::Schedule => "schedules",
            Self::Festival => "festivals",
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Entity => "entity",
            Self::Relation => "relation",
            Self::Schedule => "schedule",
            Self::Festival => "festival",
        }
    }
}

#[derive(Debug)]
pub struct SchemaError(pub String);

impl std::fmt::Display for SchemaError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "schema setup: {}", self.0)
    }
}
impl std::error::Error for SchemaError {}

/// Compiled validators for one game.
pub struct Schemas {
    pub game_schema: Value,
    pack: jsonschema::Validator,
    facts: Vec<(FactKind, jsonschema::Validator)>,
}

impl Schemas {
    /// Schemas compiled into the binary (copies of `schema/*.json` at build time).
    pub fn embedded_stardew() -> Result<Self, SchemaError> {
        let base = parse(EMBEDDED_BASE, "base.schema.json")?;
        let game = parse(EMBEDDED_STARDEW, "stardew.schema.json")?;
        Self::new(base, Some(game))
    }

    /// Load `base.schema.json` and `<game_schema_file>` from `dir`.
    pub fn from_dir(dir: &Path, game_schema_file: Option<&str>) -> Result<Self, SchemaError> {
        let read = |name: &str| -> Result<Value, SchemaError> {
            let p = dir.join(name);
            let text = std::fs::read_to_string(&p)
                .map_err(|e| SchemaError(format!("{}: {e}", p.display())))?;
            parse(&text, name)
        };
        let base = read("base.schema.json")?;
        let game = match game_schema_file {
            Some(f) => Some(read(f)?),
            None => None,
        };
        Self::new(base, game)
    }

    /// For a game key (`stardew`) use `schema/<game>.schema.json` from `dir` if it
    /// exists, else the embedded copy.
    pub fn for_game(dir: Option<&Path>, game: &str) -> Result<Self, SchemaError> {
        if let Some(dir) = dir {
            let file = format!("{game}.schema.json");
            if dir.join("base.schema.json").is_file() {
                let game_file = dir.join(&file).is_file().then_some(file.as_str());
                return Self::from_dir(dir, game_file);
            }
        }
        if game == "stardew" {
            Self::embedded_stardew()
        } else {
            let base = parse(EMBEDDED_BASE, "base.schema.json")?;
            Self::new(base, None)
        }
    }

    pub fn new(base: Value, game: Option<Value>) -> Result<Self, SchemaError> {
        let base_id = schema_id(&base)?;
        let game_id = match &game {
            Some(g) => Some(schema_id(g)?),
            None => None,
        };
        let mut builder = jsonschema::Registry::new()
            .add(&base_id, base.clone())
            .map_err(|e| SchemaError(e.to_string()))?;
        if let (Some(g), Some(id)) = (&game, &game_id) {
            builder = builder
                .add(id, g.clone())
                .map_err(|e| SchemaError(e.to_string()))?;
        }
        let registry = builder.prepare().map_err(|e| SchemaError(e.to_string()))?;
        let build = |schema: &Value| -> Result<jsonschema::Validator, SchemaError> {
            jsonschema::options()
                .with_registry(&registry)
                .build(schema)
                .map_err(|e| SchemaError(e.to_string()))
        };
        let pack_ref = game_id.clone().unwrap_or_else(|| base_id.clone());
        let pack = build(&json!({ "$ref": pack_ref }))?;
        let mut facts = Vec::new();
        for kind in FactKind::ALL {
            let def = kind.def_name();
            let mut all_of = vec![json!({ "$ref": format!("{base_id}#/$defs/{def}") })];
            if let (Some(g), Some(id)) = (&game, &game_id) {
                if g.pointer(&format!("/$defs/{def}")).is_some() {
                    all_of.push(json!({ "$ref": format!("{id}#/$defs/{def}") }));
                }
            }
            facts.push((kind, build(&json!({ "allOf": all_of }))?));
        }
        Ok(Schemas {
            game_schema: game.unwrap_or(base),
            pack,
            facts,
        })
    }

    /// Validate one fact. `Err` holds human-readable problems (at most 8).
    pub fn validate_fact(&self, kind: FactKind, fact: &Value) -> Result<(), Vec<String>> {
        let v = &self
            .facts
            .iter()
            .find(|(k, _)| *k == kind)
            .expect("all kinds compiled")
            .1;
        collect(v, fact)
    }

    /// Validate a whole pack document.
    pub fn validate_pack(&self, pack: &Value) -> Result<(), Vec<String>> {
        collect(&self.pack, pack)
    }
}

fn collect(v: &jsonschema::Validator, instance: &Value) -> Result<(), Vec<String>> {
    let errs: Vec<String> = v
        .iter_errors(instance)
        .take(8)
        .map(|e| {
            let path = e.instance_path().to_string();
            if path.is_empty() {
                e.to_string()
            } else {
                format!("{path}: {e}")
            }
        })
        .collect();
    if errs.is_empty() {
        Ok(())
    } else {
        Err(errs)
    }
}

fn parse(text: &str, name: &str) -> Result<Value, SchemaError> {
    serde_json::from_str(text).map_err(|e| SchemaError(format!("{name}: {e}")))
}

fn schema_id(schema: &Value) -> Result<String, SchemaError> {
    schema
        .get("$id")
        .and_then(Value::as_str)
        .map(str::to_owned)
        .ok_or_else(|| SchemaError("schema has no $id".into()))
}

/// Schema-validate and integrity-check a pack file's JSON. Returns the typed doc.
pub fn validate_pack_value(
    schemas: &Schemas,
    value: &Value,
) -> Result<oa_core::PackDoc, Vec<String>> {
    schemas.validate_pack(value)?;
    let doc: oa_core::PackDoc = serde_json::from_value(value.clone())
        .map_err(|e| vec![format!("does not match PackDoc: {e}")])?;
    oa_core::pack::check_integrity(&doc).map_err(|e| vec![e.to_string()])?;
    Ok(doc)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_schemas_compile_and_reject_bad_fact() {
        let s = Schemas::embedded_stardew().unwrap();
        let good = json!({
            "id": "npc:abigail", "kind": "npc", "name": "Abigail",
            "ext": { "marriageable": true },
            "source_url": "https://stardewvalleywiki.com/Abigail", "source_type": "wiki_api",
            "retrieved_at": "2026-12-19T00:00:00Z", "confidence": 0.9
        });
        s.validate_fact(FactKind::Entity, &good).unwrap();
        // Stardew rule: npc needs ext.marriageable.
        let mut bad = good.clone();
        bad["ext"] = json!({});
        assert!(s.validate_fact(FactKind::Entity, &bad).is_err());
        // Base rule: unknown top-level key.
        let mut bad2 = good.clone();
        bad2["page"] = json!("Abigail");
        assert!(s.validate_fact(FactKind::Entity, &bad2).is_err());
    }
}
