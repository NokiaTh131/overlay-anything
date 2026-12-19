//! (a) The Rust types match the JSON Schemas (the schemas are the source of truth).

mod common;

use common::{json_eq, normalize, repo_root};
use oa_core::*;
use oa_pipeline::seed::load_seed_dir;
use oa_pipeline::stardew::*;
use oa_pipeline::util::canon;
use oa_pipeline::validate::{FactKind, Schemas};
use serde_json::{json, Value};
use std::collections::BTreeSet;

fn schema(name: &str) -> Value {
    let p = repo_root().join("schema").join(name);
    serde_json::from_str(&std::fs::read_to_string(p).unwrap()).unwrap()
}

fn schema_enum(schema: &Value, def: &str) -> BTreeSet<String> {
    let ptr = format!("/$defs/{def}/enum");
    schema
        .pointer(&ptr)
        .unwrap_or_else(|| panic!("schema has no {ptr}"))
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap().to_string())
        .collect()
}

fn rust_set<T: serde::Serialize + Copy>(
    all: &[T],
    as_str: impl Fn(T) -> &'static str,
) -> BTreeSet<String> {
    let set: BTreeSet<String> = all.iter().map(|v| as_str(*v).to_string()).collect();
    assert_eq!(set.len(), all.len(), "duplicate in ALL list");
    // serde's spelling must equal as_str().
    for v in all {
        assert_eq!(serde_json::to_value(v).unwrap(), Value::from(as_str(*v)));
    }
    set
}

#[test]
fn enum_value_sets_match_schema() {
    let base = schema("base.schema.json");
    let sd = schema("stardew.schema.json");
    assert_eq!(
        schema_enum(&base, "source_type"),
        rust_set(&SourceType::ALL, SourceType::as_str)
    );
    assert_eq!(
        schema_enum(&base, "entity_kind"),
        rust_set(&EntityKind::ALL, EntityKind::as_str)
    );
    assert_eq!(
        schema_enum(&base, "predicate"),
        rust_set(&Predicate::ALL, Predicate::as_str)
    );
    assert_eq!(
        schema_enum(&base, "season"),
        rust_set(&Season::ALL, Season::as_str)
    );
    assert_eq!(
        schema_enum(&base, "weekday"),
        rust_set(&Weekday::ALL, Weekday::as_str)
    );
    assert_eq!(
        schema_enum(&base, "weather"),
        rust_set(&Weather::ALL, Weather::as_str)
    );
    assert_eq!(
        schema_enum(&sd, "item_category"),
        rust_set(&ItemCategory::ALL, ItemCategory::as_str)
    );
    let taste: BTreeSet<String> = sd
        .pointer("/$defs/item_ext/properties/universal_taste/enum")
        .unwrap()
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap().to_string())
        .collect();
    assert_eq!(
        taste,
        rust_set(&UniversalTaste::ALL, UniversalTaste::as_str)
    );
}

#[test]
fn ext_struct_fields_match_schema_properties() {
    // Every property in the schema's ext/data defs is a field of the typed struct
    // (checked by serialising a fully populated value).
    let sd = schema("stardew.schema.json");
    let props = |def: &str| -> BTreeSet<String> {
        sd.pointer(&format!("/$defs/{def}/properties"))
            .unwrap()
            .as_object()
            .unwrap()
            .keys()
            .cloned()
            .collect()
    };
    let keys = |v: Value| -> BTreeSet<String> { v.as_object().unwrap().keys().cloned().collect() };
    let s = samples();
    assert_eq!(props("npc_ext"), keys(canon(&s.npc_ext)));
    assert_eq!(props("item_ext"), keys(canon(&s.item_ext)));
    assert_eq!(props("location_ext"), keys(canon(&s.location_ext)));
    assert_eq!(props("sold_at_data"), keys(canon(&s.sold_at)));
    assert_eq!(props("found_in_data"), keys(canon(&s.found_in)));
    assert_eq!(props("crafted_from_data"), keys(canon(&s.crafted_from)));
}

struct Samples {
    npc_ext: NpcExt,
    item_ext: ItemExt,
    location_ext: LocationExt,
    sold_at: SoldAtData,
    found_in: FoundInData,
    crafted_from: CraftedFromData,
}

fn samples() -> Samples {
    Samples {
        npc_ext: NpcExt {
            birthday: Some(Birthday {
                season: Season::Fall,
                day: 13,
            }),
            marriageable: true,
            home: Some("location:pierres_general_store".into()),
            address: Some("Pierre's General Store".into()),
            occupation: Some("Shop helper".into()),
            family: Some(vec!["Caroline (mother)".into()]),
        },
        item_ext: ItemExt {
            category: ItemCategory::Crop,
            sell_price: Some(35),
            seasons: Some(vec![Season::Spring]),
            grow_days: Some(4),
            regrows: Some(false),
            energy: Some(-20),
            universal_taste: Some(UniversalTaste::Like),
        },
        location_ext: LocationExt {
            region: Some("Pelican Town".into()),
            owner: Some("npc:pierre".into()),
            open_time: Some(900),
            close_time: Some(1700),
            closed_days: Some(Weekday::ALL.to_vec()),
            hours_note: Some("note".into()),
        },
        sold_at: SoldAtData {
            price: 20,
            seasons: Some(Season::ALL.to_vec()),
            condition: Some("Year 2".into()),
        },
        found_in: FoundInData {
            seasons: Some(Season::ALL.to_vec()),
            weather: Some(Weather::ALL.to_vec()),
            from_time: Some(600),
            to_time: Some(2600),
            note: Some("x".into()),
        },
        crafted_from: CraftedFromData { quantity: 2 },
    }
}

fn prov() -> Provenance {
    Provenance {
        source_url: "https://stardewvalleywiki.com/Test".into(),
        source_type: SourceType::WikiApi,
        retrieved_at: "2026-12-19T00:00:00Z".into(),
        confidence: 0.9,
    }
}

/// A pack using every enum variant, built from Rust values.
fn sample_pack() -> PackDoc {
    let s = samples();
    let mut entities = Vec::new();
    let ent = |id: &str, kind: EntityKind, ext: Value| Entity {
        id: id.into(),
        kind,
        name: id.split(':').nth(1).unwrap().into(),
        aliases: vec!["alias".into()],
        summary: Some("summary".into()),
        ext,
        provenance: prov(),
    };
    entities.push(ent("npc:abigail", EntityKind::Npc, canon(&s.npc_ext)));
    entities.push(ent(
        "npc:pierre",
        EntityKind::Npc,
        json!({ "marriageable": false }),
    ));
    for (i, cat) in ItemCategory::ALL.iter().enumerate() {
        let mut ext = s.item_ext.clone();
        ext.category = *cat;
        ext.universal_taste = Some(UniversalTaste::ALL[i % UniversalTaste::ALL.len()]);
        entities.push(ent(
            &format!("item:{}", cat.as_str()),
            EntityKind::Item,
            canon(&ext),
        ));
    }
    entities.push(ent(
        "location:pierres_general_store",
        EntityKind::Location,
        canon(&s.location_ext),
    ));
    entities.push(ent(
        "location:pelican_town",
        EntityKind::Location,
        Value::Null,
    ));
    entities.push(ent("recipe:salad", EntityKind::Recipe, Value::Null));
    entities.push(ent(
        "quest:intro",
        EntityKind::Quest,
        json!({ "anything": 1 }),
    ));

    let mut relations = Vec::new();
    for (i, p) in Predicate::ALL.iter().enumerate() {
        let (subject, object, data) = match p {
            Predicate::SoldAt => (
                "item:seed",
                "location:pierres_general_store",
                canon(&s.sold_at),
            ),
            Predicate::FoundIn => ("item:forage", "location:pelican_town", canon(&s.found_in)),
            Predicate::CraftedFrom => ("recipe:salad", "item:crop", canon(&s.crafted_from)),
            Predicate::Produces => ("recipe:salad", "item:cooking", Value::Null),
            Predicate::LivesAt | Predicate::Runs => {
                ("npc:pierre", "location:pierres_general_store", Value::Null)
            }
            Predicate::DroppedBy => ("item:mineral", "npc:pierre", Value::Null),
            _ => (
                "npc:abigail",
                [
                    "item:gem",
                    "item:fish",
                    "item:fruit",
                    "item:other",
                    "item:tool",
                ][i % 5],
                Value::Null,
            ),
        };
        relations.push(Relation {
            subject: subject.into(),
            predicate: *p,
            object: object.into(),
            data,
            provenance: prov(),
        });
    }
    let schedules = vec![ScheduleRule {
        id: "npc:abigail/spring_mon".into(),
        npc: "npc:abigail".into(),
        priority: 70,
        label: "spring_Mon".into(),
        conditions: Conditions {
            season: Some(Season::ALL.to_vec()),
            day_of_month: Some(vec![1, 28]),
            weekday: Some(Weekday::ALL.to_vec()),
            weather: Some(Weather::ALL.to_vec()),
            heart_level: Some(HeartCondition {
                npc: Some("npc:pierre".into()),
                min: 6,
            }),
            festival: Some("festival:egg_festival".into()),
            year: Some(YearCondition {
                min: Some(1),
                max: Some(2),
            }),
        },
        entries: vec![ScheduleEntry {
            time: 900,
            location: "location:pierres_general_store".into(),
            x: Some(1),
            y: Some(-2),
            note: Some("n".into()),
        }],
        provenance: prov(),
    }];
    let festivals = Season::ALL
        .iter()
        .enumerate()
        .map(|(i, season)| Festival {
            id: if i == 0 {
                "festival:egg_festival".into()
            } else {
                format!("festival:f{i}")
            },
            name: format!("F{i}"),
            season: *season,
            day: 13,
            start_time: 900,
            end_time: 1400,
            location: "location:pelican_town".into(),
            provenance: Provenance {
                source_type: SourceType::ALL[i % 3],
                ..prov()
            },
        })
        .collect();
    PackDoc {
        schema_version: SCHEMA_VERSION,
        game: GAME_ID.into(),
        game_name: "Stardew Valley".into(),
        pack_version: "test".into(),
        data_license: "CC-BY-NC-SA-3.0".into(),
        attribution: "test".into(),
        review_status: "unreviewed".into(),
        accent: None,
        entities,
        relations,
        schedules,
        festivals,
    }
}

#[test]
fn rust_serialised_samples_validate_against_schema() {
    let schemas = Schemas::embedded_stardew().unwrap();
    let pack = sample_pack();
    let v = canon(&pack);
    schemas
        .validate_pack(&v)
        .unwrap_or_else(|e| panic!("{e:#?}"));
    for kind in FactKind::ALL {
        for fact in v[kind.array_key()].as_array().unwrap() {
            schemas
                .validate_fact(kind, fact)
                .unwrap_or_else(|e| panic!("{fact}: {e:#?}"));
        }
    }
    oa_core::pack::check_integrity(&pack).unwrap();
    // And the same pack round-trips through PackDoc unchanged.
    let back: PackDoc = serde_json::from_value(v.clone()).unwrap();
    assert!(json_eq(&canon(&back), &v));
}

#[test]
fn schema_rejects_what_rust_rejects() {
    // A few spot checks that the schema is not looser than the Rust types.
    let schemas = Schemas::embedded_stardew().unwrap();
    let mut v = canon(&sample_pack());
    v["entities"][0]["ext"]["nickname"] = json!("Abby");
    assert!(schemas.validate_pack(&v).is_err());
    assert!(serde_json::from_value::<NpcExt>(v["entities"][0]["ext"].clone()).is_err());
    let mut v = canon(&sample_pack());
    v["relations"][0]["data"]["price"] = json!(-1);
    assert!(schemas.validate_pack(&v).is_err());
}

fn check_ext_round_trip(kind: &str, ext: &Value) {
    let back = match kind {
        "npc" => canon(&serde_json::from_value::<NpcExt>(ext.clone()).unwrap()),
        "item" => canon(&serde_json::from_value::<ItemExt>(ext.clone()).unwrap()),
        "location" => canon(&serde_json::from_value::<LocationExt>(ext.clone()).unwrap()),
        _ => return,
    };
    assert!(json_eq(&back, ext), "{kind} ext round-trip:\n{ext}\n{back}");
}

fn check_data_round_trip(pred: &str, data: &Value) {
    let back = match pred {
        "sold_at" => canon(&serde_json::from_value::<SoldAtData>(data.clone()).unwrap()),
        "found_in" => canon(&serde_json::from_value::<FoundInData>(data.clone()).unwrap()),
        "crafted_from" => canon(&serde_json::from_value::<CraftedFromData>(data.clone()).unwrap()),
        _ => return,
    };
    assert!(
        json_eq(&back, data),
        "{pred} data round-trip:\n{data}\n{back}"
    );
}

/// Round-trip every schema-valid seed fact through the core model and the typed
/// Stardew extensions; works for whatever seed files exist.
#[test]
fn seed_facts_round_trip_through_rust_types() {
    let schemas = Schemas::embedded_stardew().unwrap();
    let seeds = load_seed_dir(&repo_root().join("data/stardew/seed")).unwrap();
    let mut checked = 0;
    for f in &seeds.facts {
        if schemas.validate_fact(f.kind, &f.value).is_err() {
            continue; // reported by the build test
        }
        let back = match f.kind {
            FactKind::Entity => canon(&serde_json::from_value::<Entity>(f.value.clone()).unwrap()),
            FactKind::Relation => {
                canon(&serde_json::from_value::<Relation>(f.value.clone()).unwrap())
            }
            FactKind::Schedule => {
                canon(&serde_json::from_value::<ScheduleRule>(f.value.clone()).unwrap())
            }
            FactKind::Festival => {
                canon(&serde_json::from_value::<Festival>(f.value.clone()).unwrap())
            }
        };
        assert!(
            json_eq(&normalize(&back), &normalize(&f.value)),
            "{}: round-trip mismatch\nseed: {}\nrust: {}",
            f.origin,
            f.value,
            back
        );
        match f.kind {
            FactKind::Entity => {
                if let Some(ext) = f.value.get("ext") {
                    check_ext_round_trip(f.value["kind"].as_str().unwrap(), ext);
                }
            }
            FactKind::Relation => {
                if let Some(data) = f.value.get("data") {
                    check_data_round_trip(f.value["predicate"].as_str().unwrap(), data);
                }
            }
            _ => {}
        }
        checked += 1;
    }
    eprintln!("round-tripped {checked} seed facts");
}
