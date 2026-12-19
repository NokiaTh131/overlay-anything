//! Shared helpers: build a small synthetic pack and compile it to a temp file.
//! Also used by benches/search.rs via `#[path]`.
#![allow(dead_code)]

use oa_core::model::*;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

pub fn prov() -> Provenance {
    Provenance {
        source_url: "https://example.invalid/wiki".into(),
        source_type: SourceType::WikiApi,
        retrieved_at: "2026-12-19T00:00:00Z".into(),
        confidence: 0.9,
    }
}

pub fn ent(id: &str, kind: EntityKind, name: &str, aliases: &[&str], summary: &str) -> Entity {
    Entity {
        id: id.into(),
        kind,
        name: name.into(),
        aliases: aliases.iter().map(|s| s.to_string()).collect(),
        summary: if summary.is_empty() {
            None
        } else {
            Some(summary.into())
        },
        ext: serde_json::Value::Null,
        provenance: prov(),
    }
}

pub fn rel(s: &str, p: Predicate, o: &str, data: serde_json::Value) -> Relation {
    Relation {
        subject: s.into(),
        predicate: p,
        object: o.into(),
        data,
        provenance: prov(),
    }
}

pub fn entry(time: u16, loc: &str) -> ScheduleEntry {
    ScheduleEntry {
        time,
        location: loc.into(),
        x: Some(10),
        y: Some(20),
        note: None,
    }
}

pub fn rule(
    npc: &str,
    key: &str,
    priority: u32,
    conditions: Conditions,
    entries: Vec<ScheduleEntry>,
) -> ScheduleRule {
    ScheduleRule {
        id: format!("{npc}/{key}"),
        npc: npc.into(),
        priority,
        label: key.into(),
        conditions,
        entries,
        provenance: prov(),
    }
}

/// A small hand-written pack exercising every table.
pub fn small_doc() -> PackDoc {
    let mut abigail = ent(
        "npc:abigail",
        EntityKind::Npc,
        "Abigail",
        &["Abby"],
        "Lives at Pierre's General Store with her family.",
    );
    abigail.ext = serde_json::json!({ "home": "location:pierres_general_store" });
    let entities = vec![
        ent(
            "location:pierres_general_store",
            EntityKind::Location,
            "Pierre's General Store",
            &["General Store"],
            "Shop run by Pierre.",
        ),
        ent(
            "location:town_square",
            EntityKind::Location,
            "Town Square",
            &[],
            "Center of Pelican Town.",
        ),
        ent(
            "location:mountain",
            EntityKind::Location,
            "Mountain",
            &[],
            "North of town, near the mines.",
        ),
        ent(
            "location:saloon",
            EntityKind::Location,
            "Stardrop Saloon",
            &["Saloon"],
            "Gus runs it.",
        ),
        ent(
            "location:museum",
            EntityKind::Location,
            "Museum",
            &["Library"],
            "Gunther's museum and library.",
        ),
        ent(
            "npc:pierre",
            EntityKind::Npc,
            "Pierre",
            &[],
            "Runs the general store. Sells seeds.",
        ),
        abigail,
        ent(
            "npc:gus",
            EntityKind::Npc,
            "Gus",
            &[],
            "Runs the Stardrop Saloon.",
        ),
        ent(
            "item:parsnip",
            EntityKind::Item,
            "Parsnip",
            &[],
            "A spring tuber closely related to the carrot.",
        ),
        ent(
            "item:parsnip_seeds",
            EntityKind::Item,
            "Parsnip Seeds",
            &[],
            "Plant these in the spring. Takes 4 days to mature.",
        ),
        ent(
            "item:blue_jazz",
            EntityKind::Item,
            "Blue Jazz",
            &["Jazz Seeds flower"],
            "The flower grows in a sphere to invite as many butterflies as possible.",
        ),
        ent(
            "item:amethyst",
            EntityKind::Item,
            "Amethyst",
            &[],
            "A purple variant of quartz. Abigail loves it.",
        ),
        ent(
            "item:pumpkin",
            EntityKind::Item,
            "Pumpkin",
            &[],
            "A fall favorite. Abigail loves pumpkins.",
        ),
        ent(
            "item:quartz",
            EntityKind::Item,
            "Quartz",
            &[],
            "A clear crystal found in the mines.",
        ),
        ent(
            "recipe:pumpkin_soup",
            EntityKind::Recipe,
            "Pumpkin Soup",
            &[],
            "A seasonal favorite.",
        ),
    ];
    let relations = vec![
        rel(
            "npc:abigail",
            Predicate::GiftLoves,
            "item:amethyst",
            serde_json::Value::Null,
        ),
        rel(
            "npc:abigail",
            Predicate::GiftLoves,
            "item:pumpkin",
            serde_json::Value::Null,
        ),
        rel(
            "npc:abigail",
            Predicate::LivesAt,
            "location:pierres_general_store",
            serde_json::Value::Null,
        ),
        rel(
            "item:parsnip_seeds",
            Predicate::SoldAt,
            "location:pierres_general_store",
            serde_json::json!({ "price": 20 }),
        ),
        rel(
            "npc:pierre",
            Predicate::Runs,
            "location:pierres_general_store",
            serde_json::Value::Null,
        ),
        rel(
            "recipe:pumpkin_soup",
            Predicate::CraftedFrom,
            "item:pumpkin",
            serde_json::json!({ "quantity": 1 }),
        ),
    ];
    let festivals = vec![Festival {
        id: "festival:egg_festival".into(),
        name: "Egg Festival".into(),
        season: Season::Spring,
        day: 13,
        start_time: 900,
        end_time: 1400,
        location: "location:town_square".into(),
        provenance: prov(),
    }];
    let a = "npc:abigail";
    let schedules = vec![
        rule(
            a,
            "default",
            130,
            Conditions::default(),
            vec![
                entry(900, "location:pierres_general_store"),
                entry(1300, "location:town_square"),
                entry(1900, "location:saloon"),
            ],
        ),
        rule(
            a,
            "spring_mon",
            70,
            Conditions {
                season: Some(vec![Season::Spring]),
                weekday: Some(vec![Weekday::Mon]),
                ..Default::default()
            },
            vec![
                entry(1000, "location:mountain"),
                entry(1700, "location:pierres_general_store"),
            ],
        ),
        rule(
            a,
            "rain",
            50,
            Conditions {
                weather: Some(vec![Weather::Rain]),
                ..Default::default()
            },
            vec![entry(1100, "location:museum")],
        ),
        rule(
            a,
            "egg_festival",
            10,
            Conditions {
                festival: Some("festival:egg_festival".into()),
                ..Default::default()
            },
            vec![entry(900, "location:town_square")],
        ),
    ];
    PackDoc {
        schema_version: SCHEMA_VERSION,
        game: "test_game".into(),
        game_name: "Test Game".into(),
        pack_version: "0.0.1".into(),
        data_license: "CC0-1.0".into(),
        attribution: "synthetic".into(),
        review_status: "unreviewed".into(),
        accent: None,
        entities,
        relations,
        schedules,
        festivals,
    }
}

/// `small_doc()` plus filler entities up to `n` total (for benches).
pub fn big_doc(n: usize) -> PackDoc {
    let mut doc = small_doc();
    const WORDS: [&str; 24] = [
        "golden", "ancient", "wild", "crystal", "frozen", "spicy", "sweet", "rusty", "lucky",
        "shadow", "iron", "copper", "melon", "berry", "root", "fruit", "stone", "shard", "egg",
        "fish", "leaf", "ore", "cake", "tea",
    ];
    let kinds = [
        EntityKind::Item,
        EntityKind::Item,
        EntityKind::Item,
        EntityKind::Location,
        EntityKind::Recipe,
        EntityKind::Npc,
    ];
    let mut i = 0usize;
    while doc.entities.len() < n {
        let a = WORDS[i % WORDS.len()];
        let b = WORDS[(i / WORDS.len() + 7) % WORDS.len()];
        let name = format!("{} {} {}", cap(a), cap(b), i);
        let kind = kinds[i % kinds.len()];
        let id = format!("{}:{}_{}_{}", kind.as_str(), a, b, i);
        let summary = format!(
            "Synthetic {} number {i}: a {a} {b} often found near the {} in spring and fall.",
            kind.as_str(),
            WORDS[(i * 5) % WORDS.len()]
        );
        doc.entities.push(ent(&id, kind, &name, &[], &summary));
        i += 1;
    }
    doc
}

fn cap(s: &str) -> String {
    let mut c = s.chars();
    c.next()
        .map(|f| f.to_uppercase().chain(c).collect())
        .unwrap_or_default()
}

static COUNTER: AtomicUsize = AtomicUsize::new(0);

/// A pack file in the temp dir that is deleted on drop.
pub struct TempPack(pub PathBuf);
impl Drop for TempPack {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

pub fn compile_temp(doc: &PackDoc, tag: &str) -> TempPack {
    let n = COUNTER.fetch_add(1, Ordering::Relaxed);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let path = std::env::temp_dir().join(format!(
        "oa-{tag}-{}-{n}-{nanos}.sqlite",
        std::process::id()
    ));
    oa_core::pack::compile(doc, &path).expect("compile synthetic pack");
    TempPack(path)
}

/// `data/stardew/<rel>` from the repo root.
pub fn repo_file(rel: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(rel)
}
