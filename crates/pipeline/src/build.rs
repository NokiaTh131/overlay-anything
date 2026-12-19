//! `build`: cached wiki pages + seed files -> validated staging pack + review report.

use crate::llm::{parse_schedule_output, LlmError, LlmExtractor};
use crate::merge::{merge, Candidate, RejectCategory, Rejection};
use crate::parse::{extract_item, extract_villager_page, Extracted};
use crate::review::{diff, Report, Skipped, Summary};
use crate::seed::load_seed_dir;
use crate::util::{canon, write_file};
use crate::validate::{FactKind, Schemas};
use crate::wiki::{read_cached, CachedPage, DEFAULT_API, DEFAULT_WIKI_BASE};
use oa_core::{PackDoc, Predicate, SourceType, SCHEMA_VERSION};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::{Path, PathBuf};

/// Confidence of deterministic wiki extraction.
pub const WIKI_CONFIDENCE: f64 = 0.9;

/// Pack metadata (from `scope.json`'s `pack` object, else game defaults).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PackMeta {
    pub game: String,
    pub game_name: String,
    pub pack_version: String,
    pub data_license: String,
    pub attribution: String,
    /// The game's colour in the overlay, `#RRGGBB`.
    #[serde(default)]
    pub accent: Option<String>,
}

impl PackMeta {
    pub fn default_for(game: &str) -> PackMeta {
        if game == "stardew" {
            PackMeta {
                game: crate::stardew::GAME_ID.into(),
                game_name: "Stardew Valley".into(),
                pack_version: "0.1.0".into(),
                data_license: "CC-BY-NC-SA-3.0".into(),
                attribution: "Contains data from the Stardew Valley Wiki (https://stardewvalleywiki.com), \
                              licensed CC BY-NC-SA 3.0. Stardew Valley is a trademark of ConcernedApe LLC."
                    .into(),
                accent: Some("#3D7A2A".into()),
            }
        } else {
            PackMeta {
                game: crate::util::slugify(game),
                game_name: game.into(),
                pack_version: "0.1.0".into(),
                data_license: "UNKNOWN".into(),
                attribution: "Unknown".into(),
                accent: None,
            }
        }
    }
}

/// `data/<game>/scope.json`: which wiki pages the pipeline covers.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Scope {
    #[serde(default)]
    pub wiki_api: Option<String>,
    #[serde(default)]
    pub wiki_base: Option<String>,
    #[serde(default)]
    pub pack: Option<PackMeta>,
    #[serde(default)]
    pub npcs: Vec<String>,
    #[serde(default)]
    pub items: Vec<String>,
    #[serde(default)]
    pub shops: Vec<String>,
    #[serde(default)]
    pub festivals: Vec<String>,
}

impl Scope {
    pub fn load(path: &Path) -> Result<Scope, String> {
        let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
        serde_json::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))
    }
    pub fn all_titles(&self) -> Vec<String> {
        let mut v: Vec<String> = Vec::new();
        for t in self
            .npcs
            .iter()
            .chain(&self.items)
            .chain(&self.shops)
            .chain(&self.festivals)
        {
            if !v.contains(t) {
                v.push(t.clone());
            }
        }
        v
    }
    pub fn api(&self) -> String {
        self.wiki_api.clone().unwrap_or_else(|| DEFAULT_API.into())
    }
    pub fn base(&self) -> String {
        self.wiki_base
            .clone()
            .unwrap_or_else(|| DEFAULT_WIKI_BASE.into())
    }
}

/// Repository layout, relative to a root directory.
#[derive(Debug, Clone)]
pub struct Layout {
    pub root: PathBuf,
    pub game: String,
}

impl Layout {
    pub fn new(root: impl Into<PathBuf>, game: &str) -> Self {
        Layout {
            root: root.into(),
            game: game.into(),
        }
    }
    pub fn data_dir(&self) -> PathBuf {
        self.root.join("data").join(&self.game)
    }
    pub fn seed_dir(&self) -> PathBuf {
        self.data_dir().join("seed")
    }
    pub fn scope_path(&self) -> PathBuf {
        self.data_dir().join("scope.json")
    }
    pub fn approved_pack(&self) -> PathBuf {
        self.data_dir().join("pack.json")
    }
    pub fn staging_dir(&self) -> PathBuf {
        self.root.join("staging").join(&self.game)
    }
    pub fn cache_dir(&self) -> PathBuf {
        self.root.join("cache").join("wiki")
    }
    pub fn schema_dir(&self) -> PathBuf {
        self.root.join("schema")
    }
}

/// Inputs of one build. Paths can be pointed anywhere (tests use temp dirs).
pub struct BuildConfig<'a> {
    pub game: String,
    pub seed_dir: PathBuf,
    pub scope_path: PathBuf,
    pub cache_dir: PathBuf,
    pub approved_pack: PathBuf,
    pub staging_dir: PathBuf,
    pub schemas: &'a Schemas,
    pub llm: &'a dyn LlmExtractor,
    pub generated_at: String,
    /// Merge the seed files (default). `false` = wiki extraction only, for smoke tests.
    pub use_seeds: bool,
    /// Print one line per extracted wiki page (and its parse warnings) to stderr.
    pub log_pages: bool,
}

impl<'a> BuildConfig<'a> {
    pub fn from_layout(l: &Layout, schemas: &'a Schemas, llm: &'a dyn LlmExtractor) -> Self {
        BuildConfig {
            game: l.game.clone(),
            seed_dir: l.seed_dir(),
            scope_path: l.scope_path(),
            cache_dir: l.cache_dir(),
            approved_pack: l.approved_pack(),
            staging_dir: l.staging_dir(),
            schemas,
            llm,
            generated_at: crate::util::now_rfc3339(),
            use_seeds: true,
            log_pages: false,
        }
    }
}

#[derive(Debug)]
pub enum BuildError {
    Io(String),
    /// The assembled pack failed whole-pack validation or integrity.
    PackInvalid(Vec<String>),
}

impl std::fmt::Display for BuildError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Io(m) => write!(f, "{m}"),
            Self::PackInvalid(errs) => {
                write!(f, "assembled pack is invalid:\n  {}", errs.join("\n  "))
            }
        }
    }
}
impl std::error::Error for BuildError {}

pub struct BuildOutcome {
    pub pack: PackDoc,
    pub report: Report,
    pub pack_path: PathBuf,
    pub report_md: PathBuf,
    pub report_json: PathBuf,
}

fn with_provenance(mut v: Value, page: &CachedPage, source_type: &str, confidence: f64) -> Value {
    if let Some(o) = v.as_object_mut() {
        o.insert("source_url".into(), Value::from(page.source_url.clone()));
        o.insert("source_type".into(), Value::from(source_type));
        o.insert(
            "retrieved_at".into(),
            Value::from(page.retrieved_at.clone()),
        );
        o.insert("confidence".into(), Value::from(confidence));
    }
    v
}

fn log_page(enabled: bool, kind: &str, ex: &Extracted, page: &CachedPage) {
    if !enabled {
        return;
    }
    eprintln!(
        "[parse] {} ({kind}): {} entities, {} relations, {} schedule rules{}",
        page.title,
        ex.entities.len(),
        ex.relations.len(),
        ex.schedules.len(),
        if ex.schedule_prose.is_some() {
            ", unstructured schedule text"
        } else {
            ""
        }
    );
    for n in &ex.notes {
        eprintln!("[parse]   warning: {n}");
    }
}

fn push_extracted(
    ex: Extracted,
    page: &CachedPage,
    out: &mut Vec<Candidate>,
    notes: &mut Vec<String>,
) {
    let origin = format!("wiki:{}", page.title);
    for (kind, list) in [
        (FactKind::Entity, ex.entities),
        (FactKind::Relation, ex.relations),
        (FactKind::Schedule, ex.schedules),
    ] {
        for v in list {
            out.push(Candidate {
                kind,
                value: with_provenance(v, page, "wiki_api", WIKI_CONFIDENCE),
                origin: origin.clone(),
            });
        }
    }
    notes.extend(ex.notes);
}

fn is_gift(r: &oa_core::Relation) -> bool {
    matches!(
        r.predicate,
        Predicate::GiftLoves
            | Predicate::GiftLikes
            | Predicate::GiftNeutral
            | Predicate::GiftDislikes
            | Predicate::GiftHates
    )
}

/// Run the whole build and write `staging/<game>/{pack.json,review-report.md,review-report.json}`.
pub fn build(cfg: &BuildConfig) -> Result<BuildOutcome, BuildError> {
    let mut notes: Vec<String> = Vec::new();
    let mut skipped: Vec<Skipped> = Vec::new();
    let mut pre_rejected: Vec<Rejection> = Vec::new();
    let mut candidates: Vec<Candidate> = Vec::new();

    let scope = match Scope::load(&cfg.scope_path) {
        Ok(s) => s,
        Err(e) => {
            notes.push(format!(
                "no usable scope file ({e}); building from seed files only"
            ));
            Scope::default()
        }
    };

    // 1. Deterministic wiki extraction from the cache (+ LLM for schedule prose).
    let mut llm_candidates: Vec<Candidate> = Vec::new();
    let mut handle = |title: &str, kind: &str| -> Option<CachedPage> {
        match read_cached(&cfg.cache_dir, title) {
            Some(p) => Some(p),
            None => {
                skipped.push(Skipped {
                    category: "not in wiki cache".into(),
                    page: title.into(),
                    detail: format!("{kind} page; run `oa-pipeline fetch --game {}`", cfg.game),
                });
                None
            }
        }
    };
    let mut cached_npcs = Vec::new();
    for t in &scope.npcs {
        if let Some(p) = handle(t, "npc") {
            cached_npcs.push(p);
        }
    }
    let mut cached_items = Vec::new();
    for t in &scope.items {
        if let Some(p) = handle(t, "item") {
            cached_items.push(p);
        }
    }
    let mut other_cached = Vec::new();
    for (list, kind) in [(&scope.shops, "shop"), (&scope.festivals, "festival")] {
        for t in list {
            if let Some(p) = handle(t, kind) {
                other_cached.push((p, kind));
            }
        }
    }

    for page in &cached_npcs {
        let ex = extract_villager_page(&page.resolved_title, &page.wikitext);
        log_page(cfg.log_pages, "npc", &ex, page);
        let npc_id = ex
            .entities
            .first()
            .and_then(|e| e["id"].as_str().map(str::to_owned));
        let prose = ex.schedule_prose.clone();
        push_extracted(ex, page, &mut candidates, &mut notes);
        if let (Some(prose), Some(npc_id)) = (prose, npc_id) {
            match cfg
                .llm
                .extract_schedule(&npc_id, &page.resolved_title, &prose)
            {
                Err(LlmError::Disabled) => skipped.push(Skipped {
                    category: "skipped (no LLM)".into(),
                    page: page.title.clone(),
                    detail: "schedule prose not extracted; no LLM configured".into(),
                }),
                Err(e) => skipped.push(Skipped {
                    category: "LLM error".into(),
                    page: page.title.clone(),
                    detail: e.to_string(),
                }),
                Ok(raw) => {
                    let parsed = parse_schedule_output(
                        &raw,
                        &npc_id,
                        &page.source_url,
                        &page.retrieved_at,
                        cfg.schemas,
                    );
                    for (key, reason) in parsed.rejected {
                        eprintln!("rejected LLM output for {}: {key}: {reason}", page.title);
                        pre_rejected.push(Rejection {
                            kind: "schedule".into(),
                            key: Some(key),
                            origin: format!("llm:{}", page.title),
                            category: RejectCategory::Llm,
                            reason,
                        });
                    }
                    for v in parsed.accepted {
                        llm_candidates.push(Candidate {
                            kind: FactKind::Schedule,
                            value: v,
                            origin: format!("llm:{}", page.title),
                        });
                    }
                }
            }
        }
    }
    for page in &cached_items {
        let ex = extract_item(&page.resolved_title, &page.wikitext);
        log_page(cfg.log_pages, "item", &ex, page);
        push_extracted(ex, page, &mut candidates, &mut notes);
    }
    for (page, kind) in &other_cached {
        skipped.push(Skipped {
            category: "no extractor yet".into(),
            page: page.title.clone(),
            detail: format!("{kind} page is cached but has no deterministic extractor"),
        });
    }
    candidates.extend(llm_candidates);

    // 2. Seed files.
    let seeds = if cfg.use_seeds {
        load_seed_dir(&cfg.seed_dir)
            .map_err(|e| BuildError::Io(format!("{}: {e}", cfg.seed_dir.display())))?
    } else {
        notes.push("seed files not merged (--wiki-only)".into());
        crate::seed::SeedSet::default()
    };
    for fe in seeds.file_errors {
        pre_rejected.push(Rejection {
            kind: "file".into(),
            key: None,
            origin: format!("seed:{}", fe.file),
            category: RejectCategory::File,
            reason: fe.reason,
        });
    }
    candidates.extend(seeds.facts.into_iter().map(|f| Candidate {
        kind: f.kind,
        value: f.value,
        origin: f.origin,
    }));

    // 3. Validate per fact + merge.
    let mut merged = merge(candidates, cfg.schemas);
    // The wiki's gift list for a villager is complete: drop other sources' gifts for them.
    let wiki_gifts: std::collections::HashSet<String> = merged
        .relations
        .iter()
        .filter(|r| is_gift(r) && r.provenance.source_type == SourceType::WikiApi)
        .map(|r| r.subject.clone())
        .collect();
    let before = merged.relations.len();
    merged.relations.retain(|r| {
        !(is_gift(r)
            && r.provenance.source_type != SourceType::WikiApi
            && wiki_gifts.contains(&r.subject))
    });
    if before > merged.relations.len() {
        notes.push(format!(
            "dropped {} non-wiki gift relations for villagers whose wiki page lists gifts",
            before - merged.relations.len()
        ));
    }
    let meta = scope
        .pack
        .clone()
        .unwrap_or_else(|| PackMeta::default_for(&cfg.game));
    let pack = PackDoc {
        schema_version: SCHEMA_VERSION,
        game: meta.game,
        game_name: meta.game_name,
        pack_version: meta.pack_version,
        data_license: meta.data_license,
        attribution: meta.attribution,
        review_status: "unreviewed".into(),
        accent: meta.accent,
        entities: merged.entities,
        relations: merged.relations,
        schedules: merged.schedules,
        festivals: merged.festivals,
    };

    // 4. Whole-pack validation + integrity.
    let pack_value = canon(&pack);
    let mut problems = Vec::new();
    if let Err(errs) = cfg.schemas.validate_pack(&pack_value) {
        problems.extend(errs);
    }
    if let Err(e) = oa_core::pack::check_integrity(&pack) {
        problems.push(e.to_string());
    }
    if !problems.is_empty() {
        return Err(BuildError::PackInvalid(problems));
    }

    // 5. Diff against the approved pack.
    let approved: Option<PackDoc> = if cfg.approved_pack.is_file() {
        match std::fs::read_to_string(&cfg.approved_pack)
            .map_err(|e| e.to_string())
            .and_then(|t| serde_json::from_str::<PackDoc>(&t).map_err(|e| e.to_string()))
        {
            Ok(d) => Some(d),
            Err(e) => {
                notes.push(format!(
                    "approved pack {} unreadable ({e}); diffing against nothing",
                    cfg.approved_pack.display()
                ));
                None
            }
        }
    } else {
        None
    };
    let d = diff(approved.as_ref(), &pack);
    let mut rejected = pre_rejected;
    rejected.extend(merged.rejected);
    let report = Report {
        game: cfg.game.clone(),
        generated_at: cfg.generated_at.clone(),
        review_status: pack.review_status.clone(),
        compared_with: approved
            .as_ref()
            .map(|_| cfg.approved_pack.display().to_string()),
        summary: Summary {
            entities: pack.entities.len(),
            relations: pack.relations.len(),
            schedules: pack.schedules.len(),
            festivals: pack.festivals.len(),
            added: d.added.len(),
            changed: d.changed.len(),
            removed: d.removed.len(),
            rejected: rejected.len(),
            duplicates: merged.duplicates.len(),
            skipped: skipped.len(),
        },
        added: d.added,
        changed: d.changed,
        removed: d.removed,
        rejected,
        duplicates: merged.duplicates,
        skipped,
        notes,
    };

    // 6. Write staging output.
    let pack_path = cfg.staging_dir.join("pack.json");
    let report_md = cfg.staging_dir.join("review-report.md");
    let report_json = cfg.staging_dir.join("review-report.json");
    let io = |p: &Path, e: std::io::Error| BuildError::Io(format!("{}: {e}", p.display()));
    // Serialise the typed values directly: struct field order is kept and f32
    // confidences print as short decimals.
    fn pretty<T: Serialize>(v: &T) -> String {
        serde_json::to_string_pretty(v).expect("json") + "\n"
    }
    write_file(&pack_path, &pretty(&pack)).map_err(|e| io(&pack_path, e))?;
    write_file(&report_md, &report.to_markdown()).map_err(|e| io(&report_md, e))?;
    write_file(&report_json, &pretty(&report)).map_err(|e| io(&report_json, e))?;

    // 7. Pictures: a page's picture goes to the card named like the page.
    let images = cfg.staging_dir.join("images");
    if images.is_dir() {
        std::fs::remove_dir_all(&images).map_err(|e| io(&images, e))?;
    }
    for page in cached_npcs.iter().chain(&cached_items) {
        let Ok(bytes) = std::fs::read(crate::wiki::image_cache_path(&cfg.cache_dir, &page.title))
        else {
            continue;
        };
        let card = pack.entities.iter().find(|e| {
            e.provenance.source_url == page.source_url
                && e.name.eq_ignore_ascii_case(&page.resolved_title)
        });
        if let Some(e) = card {
            std::fs::create_dir_all(&images).map_err(|e| io(&images, e))?;
            let dest = images.join(oa_core::pack::image_file_name(&e.id));
            std::fs::write(&dest, bytes).map_err(|e| io(&dest, e))?;
        }
    }

    Ok(BuildOutcome {
        pack,
        report,
        pack_path,
        report_md,
        report_json,
    })
}
