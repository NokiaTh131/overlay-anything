//! Synthetic pack for measurements when no real pack has been built yet.
//!
//! `OA_SYNTH_PACK=/tmp/synth.pack.sqlite cargo test -p oa-overlay -- --ignored write_synthetic_pack`
//!
//! Sized like the real Stardew pack is expected to be (~1.2k entities, ~6k
//! relations, ~400 schedule rules) so search/RAM numbers are representative.

use oa_core::model::*;

fn prov(i: usize) -> Provenance {
    Provenance {
        source_url: format!("https://example.invalid/wiki/Page_{i}"),
        source_type: if i.is_multiple_of(3) {
            SourceType::LlmExtracted
        } else {
            SourceType::WikiApi
        },
        retrieved_at: "2026-12-19T00:00:00Z".into(),
        confidence: 0.5 + (i % 5) as f32 * 0.1,
    }
}

const SYL: [&str; 24] = [
    "ab", "bi", "gail", "par", "snip", "pi", "erre", "wo", "od", "fi", "sh", "spr", "ing", "lea",
    "mon", "ro", "bin", "sam", "em", "ily", "ha", "ley", "ca", "rot",
];

fn name(i: usize, salt: usize) -> String {
    let a = SYL[(i * 7 + salt) % SYL.len()];
    let b = SYL[(i * 13 + salt * 3 + 5) % SYL.len()];
    let c = SYL[(i / 24 + salt) % SYL.len()];
    let mut s = format!("{a}{b}{c}");
    s[..1].make_ascii_uppercase();
    format!("{s} {i}")
}

pub fn synthetic_doc() -> PackDoc {
    let kinds = [
        (EntityKind::Npc, 60usize, "npc"),
        (EntityKind::Item, 850, "item"),
        (EntityKind::Location, 120, "location"),
        (EntityKind::Recipe, 150, "recipe"),
        (EntityKind::Quest, 60, "quest"),
    ];
    let mut entities = Vec::new();
    let mut ids: Vec<Vec<String>> = Vec::new();
    for (k_i, (kind, n, prefix)) in kinds.iter().enumerate() {
        let mut v = Vec::new();
        for i in 0..*n {
            let nm = name(i, k_i);
            let id = format!("{prefix}:{}", nm.to_lowercase().replace(' ', "_"));
            let ext = match kind {
                EntityKind::Npc => {
                    serde_json::json!({"birthday": {"season": "fall", "day": 1 + i % 28}, "marriageable": i.is_multiple_of(4)})
                }
                EntityKind::Item => {
                    serde_json::json!({"sell_price": 10 + i * 3, "category": "Vegetable", "seasons": ["spring", "summer"]})
                }
                _ => serde_json::Value::Null,
            };
            entities.push(Entity {
                id: id.clone(),
                kind: *kind,
                name: nm.clone(),
                aliases: if i.is_multiple_of(5) { vec![format!("{} alias", nm)] } else { vec![] },
                summary: Some(format!(
                    "{nm} is a {} in the valley. It is often mentioned in connection with fishing, farming and the spring festival.",
                    kind.as_str()
                )),
                ext,
                provenance: prov(i),
            });
            v.push(id);
        }
        ids.push(v);
    }
    let (npcs, items, locs, recipes) = (&ids[0], &ids[1], &ids[2], &ids[3]);
    let mut relations = Vec::new();
    let mut rel = |s: &str, p: Predicate, o: &str, data: serde_json::Value, i: usize| {
        relations.push(Relation {
            subject: s.into(),
            predicate: p,
            object: o.into(),
            data,
            provenance: prov(i),
        });
    };
    let gifts = [
        Predicate::GiftLoves,
        Predicate::GiftLikes,
        Predicate::GiftNeutral,
        Predicate::GiftDislikes,
        Predicate::GiftHates,
    ];
    for (n_i, npc) in npcs.iter().enumerate() {
        for j in 0..40 {
            let item = &items[(n_i * 37 + j * 11) % items.len()];
            rel(npc, gifts[j % 5], item, serde_json::Value::Null, j);
        }
        rel(
            npc,
            Predicate::LivesAt,
            &locs[n_i % locs.len()],
            serde_json::Value::Null,
            n_i,
        );
    }
    for (i_i, item) in items.iter().enumerate() {
        rel(
            item,
            Predicate::SoldAt,
            &locs[i_i % locs.len()],
            serde_json::json!({"price": 20 + i_i}),
            i_i,
        );
        rel(
            item,
            Predicate::FoundIn,
            &locs[(i_i * 3) % locs.len()],
            serde_json::json!({"seasons": ["fall"]}),
            i_i,
        );
    }
    for (r_i, r) in recipes.iter().enumerate() {
        for j in 0..3 {
            rel(
                r,
                Predicate::CraftedFrom,
                &items[(r_i * 5 + j) % items.len()],
                serde_json::json!({"quantity": j + 1}),
                r_i,
            );
        }
        rel(
            r,
            Predicate::Produces,
            &items[(r_i * 7) % items.len()],
            serde_json::Value::Null,
            r_i,
        );
    }
    let mut schedules = Vec::new();
    for (n_i, npc) in npcs.iter().enumerate() {
        for (p, (label, cond)) in [
            (
                "rain",
                Conditions {
                    weather: Some(vec![Weather::Rain]),
                    ..Default::default()
                },
            ),
            (
                "spring",
                Conditions {
                    season: Some(vec![Season::Spring]),
                    ..Default::default()
                },
            ),
            (
                "summer",
                Conditions {
                    season: Some(vec![Season::Summer]),
                    ..Default::default()
                },
            ),
            (
                "fri",
                Conditions {
                    weekday: Some(vec![Weekday::Fri]),
                    ..Default::default()
                },
            ),
            (
                "hearts",
                Conditions {
                    heart_level: Some(HeartCondition { npc: None, min: 6 }),
                    ..Default::default()
                },
            ),
            ("default", Conditions::default()),
        ]
        .into_iter()
        .enumerate()
        {
            let entries = (0..5)
                .map(|k| ScheduleEntry {
                    time: 600 + k as u16 * 300,
                    location: locs[(n_i + k + p) % locs.len()].clone(),
                    x: Some(10 + k as i32),
                    y: Some(20),
                    note: Some(format!("step {k}")),
                })
                .collect();
            schedules.push(ScheduleRule {
                id: format!("{npc}/{label}"),
                npc: npc.clone(),
                priority: (p as u32 + 1) * 10,
                label: label.into(),
                conditions: cond,
                entries,
                provenance: prov(p),
            });
        }
    }
    PackDoc {
        schema_version: SCHEMA_VERSION,
        game: "stardew_valley".into(),
        game_name: "Stardew Valley (synthetic)".into(),
        pack_version: "0.0.0-synthetic".into(),
        data_license: "CC0-1.0".into(),
        attribution: "synthetic test data".into(),
        review_status: "unreviewed".into(),
        accent: None,
        entities,
        relations,
        schedules,
        festivals: vec![],
    }
}

#[test]
#[ignore = "writes a file; run explicitly for measurements"]
fn write_synthetic_pack() {
    let path =
        std::env::var("OA_SYNTH_PACK").unwrap_or_else(|_| "/tmp/oa-synthetic.pack.sqlite".into());
    let doc = synthetic_doc();
    oa_core::pack::compile(&doc, std::path::Path::new(&path)).expect("compile synthetic pack");
    let pack = oa_core::Pack::open(std::path::Path::new(&path)).expect("open");
    let first = &doc.entities[0].name;
    assert!(
        !pack.search(first, 10).unwrap().is_empty(),
        "search {first}"
    );
    println!(
        "wrote {path}: {} entities, {} relations",
        doc.entities.len(),
        doc.relations.len()
    );
}

#[test]
fn synthetic_doc_is_consistent() {
    let doc = synthetic_doc();
    oa_core::pack::check_integrity(&doc).expect("integrity");
}
