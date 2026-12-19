//! The SQLite pack format. One file per game, opened read-only by the overlay.
//!
//! The format is defined here (not in the pipeline) so the reader and the
//! writer can never drift apart.

use crate::model::{PackDoc, SCHEMA_VERSION};
use rusqlite::{params, Connection};

/// Schema of a pack file. `PRAGMA user_version` holds [`SCHEMA_VERSION`].
pub const PACK_DDL: &str = r#"
CREATE TABLE meta (key TEXT PRIMARY KEY, value TEXT NOT NULL) WITHOUT ROWID;

CREATE TABLE entities (
  rowid INTEGER PRIMARY KEY,
  id TEXT NOT NULL UNIQUE,
  kind TEXT NOT NULL,
  name TEXT NOT NULL,
  name_lc TEXT NOT NULL,
  aliases TEXT NOT NULL,          -- JSON array
  summary TEXT,
  ext TEXT,                        -- JSON object or NULL
  source_url TEXT NOT NULL,
  source_type TEXT NOT NULL,
  retrieved_at TEXT NOT NULL,
  confidence REAL NOT NULL
);
CREATE INDEX entities_name_lc ON entities(name_lc);

-- Full-text index: name and aliases weigh more than the summary (see bm25 weights in search.rs).
CREATE VIRTUAL TABLE entities_fts USING fts5(
  name, aliases, summary,
  content='', contentless_delete=1,
  tokenize = 'unicode61 remove_diacritics 2'
);

-- Trigram index over names + aliases, used only for the typo-tolerant fallback.
CREATE VIRTUAL TABLE names_tri USING fts5(
  names, content='', contentless_delete=1, tokenize = 'trigram'
);

CREATE TABLE relations (
  subject TEXT NOT NULL,
  predicate TEXT NOT NULL,
  object TEXT NOT NULL,
  data TEXT,
  source_url TEXT NOT NULL,
  source_type TEXT NOT NULL,
  retrieved_at TEXT NOT NULL,
  confidence REAL NOT NULL
);
CREATE INDEX relations_subject ON relations(subject, predicate);
CREATE INDEX relations_object ON relations(object, predicate);

CREATE TABLE schedule_rules (
  id TEXT PRIMARY KEY,
  npc TEXT NOT NULL,
  priority INTEGER NOT NULL,
  label TEXT NOT NULL,
  conditions TEXT NOT NULL,       -- JSON (Conditions)
  entries TEXT NOT NULL,          -- JSON (Vec<ScheduleEntry>)
  source_url TEXT NOT NULL,
  source_type TEXT NOT NULL,
  retrieved_at TEXT NOT NULL,
  confidence REAL NOT NULL
) WITHOUT ROWID;
CREATE INDEX schedule_rules_npc ON schedule_rules(npc, priority);

CREATE TABLE festivals (
  id TEXT PRIMARY KEY,
  name TEXT NOT NULL,
  season TEXT NOT NULL,
  day INTEGER NOT NULL,
  start_time INTEGER NOT NULL,
  end_time INTEGER NOT NULL,
  location TEXT NOT NULL,
  source_url TEXT NOT NULL,
  source_type TEXT NOT NULL,
  retrieved_at TEXT NOT NULL,
  confidence REAL NOT NULL
) WITHOUT ROWID;
CREATE INDEX festivals_date ON festivals(season, day);

-- Small PNG pictures (item icons, villager portraits), keyed by entity id.
CREATE TABLE images (
  id TEXT PRIMARY KEY,
  png BLOB NOT NULL
);
"#;

/// Largest picture accepted into a pack (thumbnails are a few KB).
pub const MAX_IMAGE_BYTES: usize = 512 * 1024;

/// File name of an entity's picture in a pack's `images/` folder:
/// `item:parsnip` -> `item__parsnip.png` (`/` in sub-ids becomes `--`).
pub fn image_file_name(id: &str) -> String {
    format!("{}.png", id.replace(':', "__").replace('/', "--"))
}

/// True for bytes that start with the PNG signature.
pub fn is_png(bytes: &[u8]) -> bool {
    bytes.starts_with(b"\x89PNG\r\n\x1a\n")
}

/// Store pictures from `dir` (named by [`image_file_name`]) for the pack's
/// entities into the pack at `path`. Returns how many were stored; files that
/// are not PNG or too large are skipped.
pub fn add_images(
    doc: &PackDoc,
    path: &std::path::Path,
    dir: &std::path::Path,
) -> Result<usize, CompileError> {
    let conn = Connection::open(path)?;
    let mut st = conn.prepare("INSERT OR REPLACE INTO images(id, png) VALUES (?1, ?2)")?;
    let mut n = 0;
    for e in &doc.entities {
        let Ok(bytes) = std::fs::read(dir.join(image_file_name(&e.id))) else {
            continue;
        };
        if is_png(&bytes) && bytes.len() <= MAX_IMAGE_BYTES {
            st.execute(params![e.id, bytes])?;
            n += 1;
        }
    }
    conn.execute(
        "INSERT OR REPLACE INTO meta(key, value) VALUES ('image_count', ?1)",
        params![n.to_string()],
    )?;
    Ok(n)
}

#[derive(Debug)]
pub enum CompileError {
    Sql(rusqlite::Error),
    Json(serde_json::Error),
    Invalid(String),
}

impl std::fmt::Display for CompileError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Sql(e) => write!(f, "sqlite: {e}"),
            Self::Json(e) => write!(f, "json: {e}"),
            Self::Invalid(m) => write!(f, "invalid pack: {m}"),
        }
    }
}
impl std::error::Error for CompileError {}
impl From<rusqlite::Error> for CompileError {
    fn from(e: rusqlite::Error) -> Self {
        Self::Sql(e)
    }
}
impl From<serde_json::Error> for CompileError {
    fn from(e: serde_json::Error) -> Self {
        Self::Json(e)
    }
}

/// Write `doc` into a fresh SQLite file at `path` (overwrites).
///
/// The caller is responsible for schema validation; this only checks
/// referential integrity (every relation/schedule points at a known entity).
pub fn compile(doc: &PackDoc, path: &std::path::Path) -> Result<(), CompileError> {
    check_integrity(doc)?;
    let _ = std::fs::remove_file(path);
    let mut conn = Connection::open(path)?;
    conn.execute_batch("PRAGMA journal_mode=OFF; PRAGMA synchronous=OFF; PRAGMA page_size=4096;")?;
    conn.execute_batch(PACK_DDL)?;
    let tx = conn.transaction()?;
    {
        let mut meta = tx.prepare("INSERT INTO meta(key, value) VALUES (?1, ?2)")?;
        for (k, v) in [
            ("schema_version", doc.schema_version.to_string()),
            ("game", doc.game.clone()),
            ("game_name", doc.game_name.clone()),
            ("pack_version", doc.pack_version.clone()),
            ("data_license", doc.data_license.clone()),
            ("attribution", doc.attribution.clone()),
            ("review_status", doc.review_status.clone()),
            ("accent", doc.accent.clone().unwrap_or_default()),
            ("entity_count", doc.entities.len().to_string()),
            ("relation_count", doc.relations.len().to_string()),
            ("schedule_rule_count", doc.schedules.len().to_string()),
        ] {
            meta.execute(params![k, v])?;
        }

        let mut ent = tx.prepare(
            "INSERT INTO entities(rowid, id, kind, name, name_lc, aliases, summary, ext, source_url, source_type, retrieved_at, confidence)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
        )?;
        let mut fts = tx.prepare(
            "INSERT INTO entities_fts(rowid, name, aliases, summary) VALUES (?1, ?2, ?3, ?4)",
        )?;
        let mut tri = tx.prepare("INSERT INTO names_tri(rowid, names) VALUES (?1, ?2)")?;
        for (i, e) in doc.entities.iter().enumerate() {
            let rowid = i as i64 + 1;
            let ext = if e.ext.is_null() {
                None
            } else {
                Some(serde_json::to_string(&e.ext)?)
            };
            ent.execute(params![
                rowid,
                e.id,
                e.kind.as_str(),
                e.name,
                e.name.to_lowercase(),
                serde_json::to_string(&e.aliases)?,
                e.summary,
                ext,
                e.provenance.source_url,
                e.provenance.source_type.as_str(),
                e.provenance.retrieved_at,
                e.provenance.confidence as f64,
            ])?;
            let aliases = e.aliases.join(" ; ");
            fts.execute(params![
                rowid,
                e.name,
                aliases,
                e.summary.as_deref().unwrap_or("")
            ])?;
            let mut names = e.name.to_lowercase();
            for a in &e.aliases {
                names.push_str(" ; ");
                names.push_str(&a.to_lowercase());
            }
            tri.execute(params![rowid, names])?;
        }

        let mut rel = tx.prepare(
            "INSERT INTO relations(subject, predicate, object, data, source_url, source_type, retrieved_at, confidence)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        )?;
        for r in &doc.relations {
            let data = if r.data.is_null() {
                None
            } else {
                Some(serde_json::to_string(&r.data)?)
            };
            rel.execute(params![
                r.subject,
                r.predicate.as_str(),
                r.object,
                data,
                r.provenance.source_url,
                r.provenance.source_type.as_str(),
                r.provenance.retrieved_at,
                r.provenance.confidence as f64,
            ])?;
        }

        let mut sch = tx.prepare(
            "INSERT INTO schedule_rules(id, npc, priority, label, conditions, entries, source_url, source_type, retrieved_at, confidence)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
        )?;
        for s in &doc.schedules {
            let mut entries = s.entries.clone();
            entries.sort_by_key(|e| e.time);
            sch.execute(params![
                s.id,
                s.npc,
                s.priority,
                s.label,
                serde_json::to_string(&s.conditions)?,
                serde_json::to_string(&entries)?,
                s.provenance.source_url,
                s.provenance.source_type.as_str(),
                s.provenance.retrieved_at,
                s.provenance.confidence as f64,
            ])?;
        }

        let mut fes = tx.prepare(
            "INSERT INTO festivals(id, name, season, day, start_time, end_time, location, source_url, source_type, retrieved_at, confidence)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
        )?;
        for f in &doc.festivals {
            fes.execute(params![
                f.id,
                f.name,
                f.season.as_str(),
                f.day,
                f.start_time,
                f.end_time,
                f.location,
                f.provenance.source_url,
                f.provenance.source_type.as_str(),
                f.provenance.retrieved_at,
                f.provenance.confidence as f64,
            ])?;
        }
    }
    tx.commit()?;
    conn.execute_batch(&format!(
        "INSERT INTO entities_fts(entities_fts) VALUES('optimize');
         INSERT INTO names_tri(names_tri) VALUES('optimize');
         PRAGMA user_version = {SCHEMA_VERSION};
         ANALYZE; VACUUM;"
    ))?;
    Ok(())
}

/// Every relation, schedule rule and festival must reference known entities;
/// ids must be unique.
pub fn check_integrity(doc: &PackDoc) -> Result<(), CompileError> {
    use std::collections::HashSet;
    let mut ids = HashSet::new();
    for e in &doc.entities {
        if !ids.insert(e.id.as_str()) {
            return Err(CompileError::Invalid(format!(
                "duplicate entity id {}",
                e.id
            )));
        }
    }
    let mut problems = Vec::new();
    for r in &doc.relations {
        for end in [&r.subject, &r.object] {
            if !ids.contains(end.as_str()) {
                problems.push(format!(
                    "relation {} {} {}: unknown entity {end}",
                    r.subject,
                    r.predicate.as_str(),
                    r.object
                ));
            }
        }
    }
    let mut rule_ids = HashSet::new();
    for s in &doc.schedules {
        if !rule_ids.insert(s.id.as_str()) {
            problems.push(format!("duplicate schedule rule id {}", s.id));
        }
        if !ids.contains(s.npc.as_str()) {
            problems.push(format!("schedule {}: unknown npc {}", s.id, s.npc));
        }
        for en in &s.entries {
            if !ids.contains(en.location.as_str()) {
                problems.push(format!(
                    "schedule {}: unknown location {}",
                    s.id, en.location
                ));
            }
        }
        if let Some(f) = &s.conditions.festival {
            if !doc.festivals.iter().any(|x| &x.id == f) {
                problems.push(format!("schedule {}: unknown festival {f}", s.id));
            }
        }
    }
    for f in &doc.festivals {
        if !ids.contains(f.location.as_str()) {
            problems.push(format!(
                "festival {}: unknown location {}",
                f.id, f.location
            ));
        }
    }
    if problems.is_empty() {
        Ok(())
    } else {
        problems.truncate(50);
        Err(CompileError::Invalid(problems.join("\n")))
    }
}
