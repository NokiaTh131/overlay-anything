//! Read side: open a pack, search, get, relations, where_is().
//!
//! CONTRACT (other crates code against these signatures; do not change them
//! without updating cli/overlay):
//! - `Pack::open(path)` opens read-only, prepared statements, small page cache.
//! - `search(query, limit)` -> ranked hits: exact name/alias > prefix > full-text > fuzzy;
//!   ties broken by `EntityKind::rank()` (npc first).
//! - `get(id)` -> full entity.
//! - `relations(id)` -> outgoing and incoming edges with the other end's name.
//! - `where_is(...)` -> location + the rule that matched.

use crate::model::*;
use rusqlite::{Connection, OpenFlags, OptionalExtension};
use serde::Serialize;
use std::path::Path;

#[derive(Debug)]
pub enum Error {
    Sql(rusqlite::Error),
    Json(serde_json::Error),
    /// Pack file has a different schema version than this build understands.
    Version {
        found: i64,
        expected: u32,
    },
    NotFound(String),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Sql(e) => write!(f, "sqlite: {e}"),
            Self::Json(e) => write!(f, "json: {e}"),
            Self::Version { found, expected } => write!(
                f,
                "pack schema version {found}, this build reads {expected}"
            ),
            Self::NotFound(s) => write!(f, "not found: {s}"),
        }
    }
}
impl std::error::Error for Error {}
impl From<rusqlite::Error> for Error {
    fn from(e: rusqlite::Error) -> Self {
        Self::Sql(e)
    }
}
impl From<serde_json::Error> for Error {
    fn from(e: serde_json::Error) -> Self {
        Self::Json(e)
    }
}
pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum MatchKind {
    Exact,
    Prefix,
    FullText,
    Fuzzy,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SearchHit {
    pub id: String,
    pub kind: EntityKind,
    pub name: String,
    pub summary: Option<String>,
    pub matched_by: MatchKind,
    /// Higher is better; only comparable within one result list.
    pub score: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Direction {
    /// This entity is the subject.
    Out,
    /// This entity is the object.
    In,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct RelationView {
    pub predicate: Predicate,
    pub direction: Direction,
    pub other_id: String,
    pub other_name: String,
    pub other_kind: EntityKind,
    pub data: serde_json::Value,
    pub provenance: Provenance,
}

impl RelationView {
    /// Label from the viewed entity's point of view ("Loves", "Loved by"...).
    pub fn label(&self) -> &'static str {
        match self.direction {
            Direction::Out => self.predicate.label(),
            Direction::In => self.predicate.reverse_label(),
        }
    }
}

/// Full context for a schedule lookup.
#[derive(Debug, Clone, PartialEq)]
pub struct WhereIsQuery {
    pub season: Season,
    pub day: u8,
    /// HHMM 24h (600..=2600).
    pub time: u16,
    pub weather: Weather,
    /// Player's hearts with this NPC; `None` = assume 0.
    pub hearts: Option<u8>,
    /// In-game year; `None` = assume 1.
    pub year: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct WhereIs {
    pub npc: String,
    pub npc_name: String,
    pub location_id: String,
    pub location_name: String,
    pub x: Option<i32>,
    pub y: Option<i32>,
    pub note: Option<String>,
    /// Time of the schedule entry the NPC is following (HHMM). `None` when
    /// before the first entry (NPC is at home).
    pub since: Option<u16>,
    /// Time of the next entry, if any.
    pub until: Option<u16>,
    pub rule_id: String,
    pub rule_label: String,
    pub rule_priority: u32,
    /// Active festival id, if the matched rule was a festival rule.
    pub festival: Option<String>,
    pub source_url: String,
    pub source_type: SourceType,
    pub confidence: f32,
}

/// Row counts of a pack, for `oa info` and diagnostics.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PackStats {
    /// Entity count per kind, in `EntityKind::ALL` order (kinds with 0 included).
    pub entities: Vec<(EntityKind, u64)>,
    pub relations: u64,
    pub schedule_rules: u64,
    pub festivals: u64,
}

impl PackStats {
    pub fn total_entities(&self) -> u64 {
        self.entities.iter().map(|(_, n)| n).sum()
    }
}

/// A read-only handle on a pack file.
///
/// Holds one SQLite connection with a small page cache and a cache of
/// prepared statements; nothing else is kept in memory. Not `Sync`: use one
/// `Pack` per thread (opening is cheap, ~1 ms).
pub struct Pack {
    conn: Connection,
}

const SQL_EXACT: &str = "SELECT e.rowid, e.id, e.kind, e.name, e.summary FROM entities e WHERE e.name_lc = ?1 OR e.id = ?2 LIMIT ?3";

const SQL_PREFIX: &str = "SELECT e.rowid, e.id, e.kind, e.name, e.summary FROM entities e
     WHERE e.name_lc > ?1 AND e.name_lc < ?2 ORDER BY length(e.name_lc) LIMIT ?3";

/// bm25 column weights for `entities_fts(name, aliases, summary)`.
const SQL_FTS: &str = "SELECT e.rowid, e.id, e.kind, e.name, e.summary, e.aliases, bm25(entities_fts, 10.0, 6.0, 1.0) AS s
     FROM entities_fts JOIN entities e ON e.rowid = entities_fts.rowid
     WHERE entities_fts MATCH ?1 ORDER BY s LIMIT ?2";

const SQL_TRI: &str = "SELECT e.rowid, e.id, e.kind, e.name, e.summary, e.aliases
     FROM names_tri JOIN entities e ON e.rowid = names_tri.rowid
     WHERE names_tri MATCH ?1 ORDER BY bm25(names_tri) LIMIT ?2";

/// Most trigram candidates reranked by edit distance.
const FUZZY_CANDIDATES: i64 = 64;
/// Most trigrams taken from a long query.
const MAX_TRIGRAMS: usize = 32;

#[derive(Debug)]
struct Cand {
    rowid: i64,
    id: String,
    kind: EntityKind,
    name: String,
    summary: Option<String>,
    tier: MatchKind,
    /// Within-tier score in 0..100, higher is better.
    within: f64,
}

impl Cand {
    fn key(&self) -> (MatchKind, std::cmp::Reverse<OrdF64>, u8, usize) {
        (
            self.tier,
            std::cmp::Reverse(OrdF64(self.within)),
            self.kind.rank(),
            self.name.len(),
        )
    }
    fn into_hit(self) -> SearchHit {
        let base = match self.tier {
            MatchKind::Exact => 400.0,
            MatchKind::Prefix => 300.0,
            MatchKind::FullText => 200.0,
            MatchKind::Fuzzy => 100.0,
        };
        SearchHit {
            id: self.id,
            kind: self.kind,
            name: self.name,
            summary: self.summary,
            matched_by: self.tier,
            score: base + self.within.clamp(0.0, 99.0),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct OrdF64(f64);
impl Eq for OrdF64 {}
impl PartialOrd for OrdF64 {
    fn partial_cmp(&self, o: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(o))
    }
}
impl Ord for OrdF64 {
    fn cmp(&self, o: &Self) -> std::cmp::Ordering {
        self.0.total_cmp(&o.0)
    }
}

fn bad_data(msg: String) -> Error {
    Error::Json(<serde_json::Error as serde::de::Error>::custom(msg))
}

fn parse_kind(s: &str) -> Result<EntityKind> {
    EntityKind::parse(s).ok_or_else(|| bad_data(format!("unknown entity kind {s:?}")))
}

fn parse_source_type(s: &str) -> Result<SourceType> {
    SourceType::ALL
        .into_iter()
        .find(|t| t.as_str() == s)
        .ok_or_else(|| bad_data(format!("unknown source_type {s:?}")))
}

fn parse_predicate(s: &str) -> Result<Predicate> {
    Predicate::parse(s).ok_or_else(|| bad_data(format!("unknown predicate {s:?}")))
}

fn parse_json_opt(s: Option<String>) -> Result<serde_json::Value> {
    Ok(match s {
        Some(s) => serde_json::from_str(&s)?,
        None => serde_json::Value::Null,
    })
}

/// Lower-case and collapse whitespace: "  Blue   JAZZ " -> "blue jazz".
pub(crate) fn normalize(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for w in s.split_whitespace() {
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(&w.to_lowercase());
    }
    out
}

/// FTS5 expression for a user query: every token quoted (so FTS syntax in
/// the input is inert), AND-ed, last token as a prefix. `None` if no tokens.
pub(crate) fn fts_expr(q: &str) -> Option<String> {
    let tokens: Vec<&str> = q
        .split(|c: char| !c.is_alphanumeric())
        .filter(|t| !t.is_empty())
        .collect();
    let last = tokens.len().checked_sub(1)?;
    let mut expr = String::with_capacity(q.len() + tokens.len() * 4);
    for (i, t) in tokens.iter().enumerate() {
        if i > 0 {
            expr.push(' ');
        }
        push_quoted(&mut expr, t);
        if i == last {
            expr.push('*');
        }
    }
    Some(expr)
}

/// OR of the query's distinct trigrams, quoted, for the `names_tri` table.
pub(crate) fn trigram_expr(q: &str) -> Option<String> {
    let chars: Vec<char> = q.chars().collect();
    let mut seen: Vec<[char; 3]> = Vec::new();
    for w in chars.windows(3) {
        let t = [w[0], w[1], w[2]];
        if !seen.contains(&t) {
            seen.push(t);
            if seen.len() == MAX_TRIGRAMS {
                break;
            }
        }
    }
    if seen.is_empty() {
        return None;
    }
    let mut expr = String::new();
    for (i, t) in seen.iter().enumerate() {
        if i > 0 {
            expr.push_str(" OR ");
        }
        push_quoted(&mut expr, &t.iter().collect::<String>());
    }
    Some(expr)
}

fn push_quoted(out: &mut String, t: &str) {
    out.push('"');
    for c in t.chars() {
        if c == '"' {
            out.push('"');
        }
        out.push(c);
    }
    out.push('"');
}

/// Slug per docs/seed-format.md: "Pierre's General Store" -> "pierres_general_store".
pub(crate) fn slugify(s: &str) -> String {
    let mut out = String::new();
    let mut pending_sep = false;
    for c in s.chars().flat_map(char::to_lowercase) {
        if c == '\'' || c == '\u{2019}' || c == '.' {
            continue;
        }
        if c.is_ascii_alphanumeric() {
            if pending_sep && !out.is_empty() {
                out.push('_');
            }
            pending_sep = false;
            out.push(c);
        } else {
            pending_sep = true;
        }
    }
    out
}

fn hit_row(r: &rusqlite::Row<'_>, tier: MatchKind, within: f64) -> Result<Cand> {
    let kind: String = r.get(2)?;
    Ok(Cand {
        rowid: r.get(0)?,
        id: r.get(1)?,
        kind: parse_kind(&kind)?,
        name: r.get(3)?,
        summary: r.get(4)?,
        tier,
        within,
    })
}

impl Pack {
    /// Open a pack read-only. Fails with [`Error::Version`] if the file's
    /// `PRAGMA user_version` differs from [`SCHEMA_VERSION`].
    pub fn open(path: &Path) -> Result<Pack> {
        let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX;
        let conn = Connection::open_with_flags(path, flags)?;
        let found: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        if found != i64::from(SCHEMA_VERSION) {
            return Err(Error::Version {
                found,
                expected: SCHEMA_VERSION,
            });
        }
        // ~256 KiB page cache, no mmap, temp b-trees in RAM, never write.
        conn.execute_batch("PRAGMA query_only = ON; PRAGMA cache_size = -256; PRAGMA mmap_size = 0; PRAGMA temp_store = MEMORY;")?;
        conn.set_prepared_statement_cache_capacity(24);
        Ok(Pack { conn })
    }

    /// PNG picture of an entity, if the pack has one. Packs built before
    /// pictures existed have no `images` table; they simply have none.
    pub fn image(&self, id: &str) -> Result<Option<Vec<u8>>> {
        let Ok(mut st) = self
            .conn
            .prepare_cached("SELECT png FROM images WHERE id = ?1")
        else {
            return Ok(None);
        };
        Ok(st.query_row([id], |r| r.get(0)).optional()?)
    }

    pub fn meta(&self, key: &str) -> Result<Option<String>> {
        let mut st = self
            .conn
            .prepare_cached("SELECT value FROM meta WHERE key = ?1")?;
        Ok(st.query_row([key], |r| r.get(0)).optional()?)
    }

    /// All meta key/value pairs, sorted by key.
    pub fn meta_all(&self) -> Result<Vec<(String, String)>> {
        let mut st = self
            .conn
            .prepare_cached("SELECT key, value FROM meta ORDER BY key")?;
        let rows = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn stats(&self) -> Result<PackStats> {
        let mut entities: Vec<(EntityKind, u64)> =
            EntityKind::ALL.iter().map(|&k| (k, 0)).collect();
        {
            let mut st = self
                .conn
                .prepare_cached("SELECT kind, count(*) FROM entities GROUP BY kind")?;
            let mut rows = st.query([])?;
            while let Some(r) = rows.next()? {
                let k: String = r.get(0)?;
                let n: i64 = r.get(1)?;
                let k = parse_kind(&k)?;
                if let Some(slot) = entities.iter_mut().find(|(x, _)| *x == k) {
                    slot.1 = n as u64;
                }
            }
        }
        let count = |table: &str| -> Result<u64> {
            let n: i64 = self
                .conn
                .prepare_cached(&format!("SELECT count(*) FROM {table}"))?
                .query_row([], |r| r.get(0))?;
            Ok(n as u64)
        };
        Ok(PackStats {
            entities,
            relations: count("relations")?,
            schedule_rules: count("schedule_rules")?,
            festivals: count("festivals")?,
        })
    }

    /// Ranked search: exact name/alias > name prefix > full-text (bm25, name and
    /// aliases weighted above summary) > typo-tolerant fallback (trigram
    /// candidates reranked by Damerau-Levenshtein). Ties: `EntityKind::rank()`.
    /// Never errors on user syntax; an empty query returns no hits.
    pub fn search(&self, query: &str, limit: usize) -> Result<Vec<SearchHit>> {
        let q = normalize(query);
        if q.is_empty() || limit == 0 {
            return Ok(Vec::new());
        }
        let lim = limit as i64;
        let mut cands: Vec<Cand> = Vec::with_capacity(limit * 2);

        // 1. Exact name (indexed), and exact id.
        {
            let mut st = self.conn.prepare_cached(SQL_EXACT)?;
            let mut rows = st.query(rusqlite::params![q, query.trim(), lim])?;
            while let Some(r) = rows.next()? {
                cands.push(hit_row(r, MatchKind::Exact, 10.0)?);
            }
        }

        // 2. Whole-name prefix (indexed range scan), shortest names first.
        {
            let mut upper = q.clone();
            upper.push(char::MAX);
            let mut st = self.conn.prepare_cached(SQL_PREFIX)?;
            let mut rows = st.query(rusqlite::params![q, upper, lim])?;
            let qlen = q.chars().count() as f64;
            while let Some(r) = rows.next()? {
                let mut c = hit_row(r, MatchKind::Prefix, 0.0)?;
                c.within = 10.0 * qlen / c.name.chars().count().max(1) as f64;
                cands.push(c);
            }
        }

        // 3. Full text. Also catches exact/prefix alias matches.
        if let Some(expr) = fts_expr(&q) {
            let mut st = self.conn.prepare_cached(SQL_FTS)?;
            let mut rows = st.query(rusqlite::params![expr, lim.max(10) * 2])?;
            while let Some(r) = rows.next()? {
                let bm25: f64 = r.get(6)?;
                let mut c = hit_row(r, MatchKind::FullText, -bm25)?;
                let aliases: String = r.get(5)?;
                if aliases.len() > 2 {
                    let aliases: Vec<String> = serde_json::from_str(&aliases)?;
                    for a in aliases.iter().map(|a| normalize(a)) {
                        if a == q {
                            (c.tier, c.within) = (MatchKind::Exact, 9.0);
                            break;
                        }
                        if a.starts_with(&q) && c.tier != MatchKind::Prefix {
                            (c.tier, c.within) =
                                (MatchKind::Prefix, 9.0 * q.len() as f64 / a.len() as f64);
                        }
                    }
                }
                cands.push(c);
            }
        }

        let mut hits = finish(cands, usize::MAX);

        // 4. Typo-tolerant fallback when the above found too little (and no
        //    exact match, which means the user typed a real name).
        if hits.len() < limit && hits.first().is_none_or(|h| h.tier != MatchKind::Exact) {
            let max = crate::fuzzy::max_edits(q.chars().count());
            if max > 0 {
                if let Some(expr) = trigram_expr(&q) {
                    let qc: Vec<char> = q.chars().collect();
                    let words = q.split(' ').count();
                    let mut st = self.conn.prepare_cached(SQL_TRI)?;
                    let mut rows = st.query(rusqlite::params![expr, FUZZY_CANDIDATES])?;
                    while let Some(r) = rows.next()? {
                        let rowid: i64 = r.get(0)?;
                        if hits.iter().any(|h| h.rowid == rowid) {
                            continue;
                        }
                        let name: String = r.get(3)?;
                        let mut best =
                            crate::fuzzy::best_distance(&qc, words, &name.to_lowercase(), max);
                        let aliases: String = r.get(5)?;
                        if aliases.len() > 2 {
                            for a in serde_json::from_str::<Vec<String>>(&aliases)? {
                                if let Some(d) =
                                    crate::fuzzy::best_distance(&qc, words, &normalize(&a), max)
                                {
                                    let d = d + 0.25;
                                    if best.is_none_or(|b| d < b) {
                                        best = Some(d);
                                    }
                                }
                            }
                        }
                        if let Some(d) = best {
                            hits.push(hit_row(r, MatchKind::Fuzzy, 10.0 - 2.0 * d)?);
                        }
                    }
                    hits = finish(hits, usize::MAX);
                }
            }
        }
        hits.truncate(limit);
        Ok(hits.into_iter().map(Cand::into_hit).collect())
    }

    pub fn get(&self, id: &str) -> Result<Option<Entity>> {
        let mut st = self.conn.prepare_cached(
            "SELECT id, kind, name, aliases, summary, ext, source_url, source_type, retrieved_at, confidence FROM entities WHERE id = ?1",
        )?;
        let mut rows = st.query([id])?;
        let Some(r) = rows.next()? else {
            return Ok(None);
        };
        let kind: String = r.get(1)?;
        let aliases: String = r.get(3)?;
        let st_: String = r.get(7)?;
        Ok(Some(Entity {
            id: r.get(0)?,
            kind: parse_kind(&kind)?,
            name: r.get(2)?,
            aliases: serde_json::from_str(&aliases)?,
            summary: r.get(4)?,
            ext: parse_json_opt(r.get(5)?)?,
            provenance: Provenance {
                source_url: r.get(6)?,
                source_type: parse_source_type(&st_)?,
                retrieved_at: r.get(8)?,
                confidence: r.get::<_, f64>(9)? as f32,
            },
        }))
    }

    /// Resolve a user-typed name or id to an entity id: exact id, `<kind>:<slug>`
    /// of the input, exact name, then the best search hit (any match kind,
    /// typo-tolerant). With `kind`, only entities of that kind are returned.
    pub fn resolve(&self, name_or_id: &str, kind: Option<EntityKind>) -> Result<Option<String>> {
        let input = name_or_id.trim();
        if input.is_empty() {
            return Ok(None);
        }
        let ok_kind = |k: &str| kind.is_none_or(|want| want.as_str() == k);
        let mut by_id = self
            .conn
            .prepare_cached("SELECT kind FROM entities WHERE id = ?1")?;
        if let Some(k) = by_id
            .query_row([input], |r| r.get::<_, String>(0))
            .optional()?
        {
            if ok_kind(&k) {
                return Ok(Some(input.to_string()));
            }
        }
        if let Some(want) = kind {
            if !input.contains(':') {
                let id = format!("{}:{}", want.as_str(), slugify(input));
                if by_id
                    .query_row([&id], |r| r.get::<_, String>(0))
                    .optional()?
                    .is_some()
                {
                    return Ok(Some(id));
                }
            }
        }
        drop(by_id);
        let limit = if kind.is_some() { 25 } else { 1 };
        Ok(self
            .search(input, limit)?
            .into_iter()
            .find(|h| kind.is_none_or(|k| h.kind == k))
            .map(|h| h.id))
    }

    /// Outgoing (`Direction::Out`) then incoming edges, each joined with the
    /// other end's name and kind; sorted by predicate then the other's name.
    pub fn relations(&self, id: &str) -> Result<Vec<RelationView>> {
        let mut st = self.conn.prepare_cached(
            "SELECT r.predicate, 0, r.object, e.name, e.kind, r.data, r.source_url, r.source_type, r.retrieved_at, r.confidence
               FROM relations r JOIN entities e ON e.id = r.object WHERE r.subject = ?1
             UNION ALL
             SELECT r.predicate, 1, r.subject, e.name, e.kind, r.data, r.source_url, r.source_type, r.retrieved_at, r.confidence
               FROM relations r JOIN entities e ON e.id = r.subject WHERE r.object = ?1",
        )?;
        let mut rows = st.query([id])?;
        let mut out = Vec::new();
        while let Some(r) = rows.next()? {
            let p: String = r.get(0)?;
            let dir: i64 = r.get(1)?;
            let k: String = r.get(4)?;
            let s: String = r.get(7)?;
            out.push(RelationView {
                predicate: parse_predicate(&p)?,
                direction: if dir == 0 {
                    Direction::Out
                } else {
                    Direction::In
                },
                other_id: r.get(2)?,
                other_name: r.get(3)?,
                other_kind: parse_kind(&k)?,
                data: parse_json_opt(r.get(5)?)?,
                provenance: Provenance {
                    source_url: r.get(6)?,
                    source_type: parse_source_type(&s)?,
                    retrieved_at: r.get(8)?,
                    confidence: r.get::<_, f64>(9)? as f32,
                },
            });
        }
        let pidx = |p: Predicate| {
            Predicate::ALL
                .iter()
                .position(|&x| x == p)
                .unwrap_or(usize::MAX)
        };
        out.sort_by(|a, b| {
            (
                a.direction == Direction::In,
                pidx(a.predicate),
                &a.other_name,
            )
                .cmp(&(
                    b.direction == Direction::In,
                    pidx(b.predicate),
                    &b.other_name,
                ))
        });
        Ok(out)
    }

    pub fn where_is(
        &self,
        npc: &str,
        season: Season,
        day: u8,
        time: u16,
        weather: Weather,
    ) -> Result<Option<WhereIs>> {
        self.where_is_with(
            npc,
            &WhereIsQuery {
                season,
                day,
                time,
                weather,
                hearts: None,
                year: None,
            },
        )
    }

    /// Where an NPC is. `npc` may be an id (`npc:abigail`) or a name (`Abigail`).
    /// `Err(NotFound)` for an unknown NPC; `Ok(None)` when the NPC has no
    /// schedule rules or none of them matches. See [`crate::schedule`].
    pub fn where_is_with(&self, npc: &str, q: &WhereIsQuery) -> Result<Option<WhereIs>> {
        let id = self
            .resolve(npc, Some(EntityKind::Npc))?
            .ok_or_else(|| Error::NotFound(npc.to_string()))?;
        let rules = self.rules_for(&id)?;
        if rules.is_empty() {
            return Ok(None);
        }
        let (npc_name, home) = {
            let mut st = self.conn.prepare_cached(
                "SELECT name, json_extract(ext, '$.home') FROM entities WHERE id = ?1",
            )?;
            st.query_row([&id], |r| {
                let home = r
                    .get_ref(1)?
                    .as_str_or_null()
                    .ok()
                    .flatten()
                    .map(str::to_string);
                Ok((r.get::<_, String>(0)?, home))
            })?
        };
        let festivals = self.festivals_on(q.season, q.day)?;
        let ctx =
            crate::schedule::Context::new(q.season, q.day, q.weather, q.hearts, q.year, &festivals);
        let Some(res) = crate::schedule::evaluate(&rules, &ctx, q.time, home.as_deref()) else {
            return Ok(None);
        };
        let location_name = self
            .name_of(&res.location)?
            .unwrap_or_else(|| res.location.clone());
        let rule = res.rule;
        Ok(Some(WhereIs {
            npc: id,
            npc_name,
            location_id: res.location,
            location_name,
            x: res.x,
            y: res.y,
            note: res.note,
            since: res.since,
            until: res.until,
            rule_id: rule.id.clone(),
            rule_label: rule.label.clone(),
            rule_priority: rule.priority,
            festival: rule.conditions.festival.clone(),
            source_url: rule.provenance.source_url.clone(),
            source_type: rule.provenance.source_type,
            confidence: rule.provenance.confidence,
        }))
    }

    /// All schedule rules for an NPC (id, or a name resolved to an NPC), by priority.
    pub fn schedule_rules(&self, npc: &str) -> Result<Vec<ScheduleRule>> {
        let rules = self.rules_for(npc)?;
        if !rules.is_empty() {
            return Ok(rules);
        }
        match self.resolve(npc, Some(EntityKind::Npc))? {
            Some(id) if id != npc => self.rules_for(&id),
            _ => Ok(rules),
        }
    }

    /// Festival ids held on `season` `day`.
    pub fn festivals_on(&self, season: Season, day: u8) -> Result<Vec<String>> {
        let mut st = self
            .conn
            .prepare_cached("SELECT id FROM festivals WHERE season = ?1 AND day = ?2")?;
        let rows = st.query_map(rusqlite::params![season.as_str(), day], |r| r.get(0))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Display name of an entity id.
    pub fn name_of(&self, id: &str) -> Result<Option<String>> {
        let mut st = self
            .conn
            .prepare_cached("SELECT name FROM entities WHERE id = ?1")?;
        Ok(st.query_row([id], |r| r.get(0)).optional()?)
    }

    fn rules_for(&self, npc_id: &str) -> Result<Vec<ScheduleRule>> {
        let mut st = self.conn.prepare_cached(
            "SELECT id, npc, priority, label, conditions, entries, source_url, source_type, retrieved_at, confidence
             FROM schedule_rules WHERE npc = ?1 ORDER BY priority, id",
        )?;
        let mut rows = st.query([npc_id])?;
        let mut out = Vec::new();
        while let Some(r) = rows.next()? {
            let cond: String = r.get(4)?;
            let entries: String = r.get(5)?;
            let s: String = r.get(7)?;
            out.push(ScheduleRule {
                id: r.get(0)?,
                npc: r.get(1)?,
                priority: r.get(2)?,
                label: r.get(3)?,
                conditions: serde_json::from_str(&cond)?,
                entries: serde_json::from_str(&entries)?,
                provenance: Provenance {
                    source_url: r.get(6)?,
                    source_type: parse_source_type(&s)?,
                    retrieved_at: r.get(8)?,
                    confidence: r.get::<_, f64>(9)? as f32,
                },
            });
        }
        Ok(out)
    }
}

/// Sort by rank key and keep the best candidate per entity.
fn finish(mut cands: Vec<Cand>, limit: usize) -> Vec<Cand> {
    cands.sort_by(|a, b| a.key().cmp(&b.key()).then_with(|| a.name.cmp(&b.name)));
    let mut out: Vec<Cand> = Vec::with_capacity(cands.len().min(limit));
    for c in cands {
        if out.len() == limit {
            break;
        }
        if !out.iter().any(|o| o.rowid == c.rowid) {
            out.push(c);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fts_expressions_are_quoted() {
        assert_eq!(fts_expr("blue jaz").unwrap(), r#""blue" "jaz"*"#);
        assert_eq!(
            fts_expr(r#"a" OR NEAR(b*"#).unwrap(),
            r#""a" "OR" "NEAR" "b"*"#
        );
        assert_eq!(fts_expr("  ***  "), None);
        assert_eq!(trigram_expr("ab"), None);
        assert_eq!(trigram_expr(r#"a"bc"#).unwrap(), r#""a""b" OR """bc""#);
        assert_eq!(trigram_expr("aaaa").unwrap(), r#""aaa""#);
    }

    #[test]
    fn normalize_and_slug() {
        assert_eq!(normalize("  Blue   JAZZ "), "blue jazz");
        assert_eq!(slugify("Pierre's General Store"), "pierres_general_store");
        assert_eq!(slugify("Blue Jazz"), "blue_jazz");
        assert_eq!(slugify("Mr. Qi"), "mr_qi");
    }
}
