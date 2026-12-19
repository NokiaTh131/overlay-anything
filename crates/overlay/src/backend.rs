//! The core calls the overlay makes, behind a trait so state tests can use a fake.

use oa_core::query::Result;
use oa_core::{Entity, Pack, RelationView, SearchHit, WhereIs, WhereIsQuery};

/// Read-only knowledge source (a pack, or a fake in tests).
pub trait Backend {
    fn search(&self, query: &str, limit: usize) -> Result<Vec<SearchHit>>;
    fn get(&self, id: &str) -> Result<Option<Entity>>;
    fn relations(&self, id: &str) -> Result<Vec<RelationView>>;
    fn where_is(&self, npc: &str, q: &WhereIsQuery) -> Result<Option<WhereIs>>;
    fn meta(&self, key: &str) -> Result<Option<String>>;
    /// PNG picture of an entity, if the pack has one.
    fn image(&self, _id: &str) -> Result<Option<Vec<u8>>> {
        Ok(None)
    }
}

impl Backend for Pack {
    fn search(&self, query: &str, limit: usize) -> Result<Vec<SearchHit>> {
        Pack::search(self, query, limit)
    }
    fn get(&self, id: &str) -> Result<Option<Entity>> {
        Pack::get(self, id)
    }
    fn relations(&self, id: &str) -> Result<Vec<RelationView>> {
        Pack::relations(self, id)
    }
    fn where_is(&self, npc: &str, q: &WhereIsQuery) -> Result<Option<WhereIs>> {
        Pack::where_is_with(self, npc, q)
    }
    fn meta(&self, key: &str) -> Result<Option<String>> {
        Pack::meta(self, key)
    }
    fn image(&self, id: &str) -> Result<Option<Vec<u8>>> {
        Pack::image(self, id)
    }
}

/// In-memory fake used by unit tests (no SQLite, no window).
#[cfg(test)]
pub mod fake {
    use super::*;
    use oa_core::{Direction, EntityKind, MatchKind, Predicate, Provenance, SourceType, Weather};
    use std::cell::Cell;

    pub struct FakeBackend {
        entities: Vec<Entity>,
        relations: Vec<(String, RelationView)>,
        searches: Cell<u32>,
        wheres: Cell<u32>,
    }

    fn prov() -> Provenance {
        Provenance {
            source_url: "https://example.invalid/wiki".into(),
            source_type: SourceType::WikiApi,
            retrieved_at: "2026-01-01T00:00:00Z".into(),
            confidence: 0.9,
        }
    }

    fn ent(id: &str, kind: EntityKind, name: &str, ext: serde_json::Value) -> Entity {
        Entity {
            id: id.into(),
            kind,
            name: name.into(),
            aliases: vec![],
            summary: Some(format!("About {name}")),
            ext,
            provenance: prov(),
        }
    }

    fn rel(p: Predicate, d: Direction, other: &Entity) -> RelationView {
        RelationView {
            predicate: p,
            direction: d,
            other_id: other.id.clone(),
            other_name: other.name.clone(),
            other_kind: other.kind,
            data: serde_json::Value::Null,
            provenance: prov(),
        }
    }

    impl FakeBackend {
        pub fn sample() -> Self {
            let abigail = ent(
                "npc:abigail",
                EntityKind::Npc,
                "Abigail",
                serde_json::json!({"birthday": {"season": "fall", "day": 13}}),
            );
            let amethyst = ent(
                "item:amethyst",
                EntityKind::Item,
                "Amethyst",
                serde_json::json!({"sell_price": 100}),
            );
            let pumpkin = ent(
                "item:pumpkin",
                EntityKind::Item,
                "Pumpkin",
                serde_json::Value::Null,
            );
            let store = ent(
                "location:pierres_general_store",
                EntityKind::Location,
                "Pierre's General Store",
                serde_json::Value::Null,
            );
            let relations = vec![
                (
                    "npc:abigail".to_string(),
                    rel(Predicate::GiftLoves, Direction::Out, &amethyst),
                ),
                (
                    "npc:abigail".to_string(),
                    rel(Predicate::GiftLoves, Direction::Out, &pumpkin),
                ),
                (
                    "npc:abigail".to_string(),
                    rel(Predicate::LivesAt, Direction::Out, &store),
                ),
                (
                    "item:amethyst".to_string(),
                    rel(Predicate::GiftLoves, Direction::In, &abigail),
                ),
            ];
            Self {
                entities: vec![abigail, amethyst, pumpkin, store],
                relations,
                searches: Cell::new(0),
                wheres: Cell::new(0),
            }
        }
        pub fn search_calls(&self) -> u32 {
            self.searches.get()
        }
        pub fn where_calls(&self) -> u32 {
            self.wheres.get()
        }
    }

    impl Backend for FakeBackend {
        fn search(&self, query: &str, limit: usize) -> Result<Vec<SearchHit>> {
            self.searches.set(self.searches.get() + 1);
            let q = query.to_lowercase();
            Ok(self
                .entities
                .iter()
                .filter(|e| e.name.to_lowercase().contains(&q))
                .take(limit)
                .map(|e| SearchHit {
                    id: e.id.clone(),
                    kind: e.kind,
                    name: e.name.clone(),
                    summary: e.summary.clone(),
                    matched_by: MatchKind::Prefix,
                    score: 1.0,
                })
                .collect())
        }
        fn get(&self, id: &str) -> Result<Option<Entity>> {
            Ok(self.entities.iter().find(|e| e.id == id).cloned())
        }
        fn relations(&self, id: &str) -> Result<Vec<RelationView>> {
            Ok(self
                .relations
                .iter()
                .filter(|(s, _)| s == id)
                .map(|(_, r)| r.clone())
                .collect())
        }
        fn where_is(&self, npc: &str, q: &WhereIsQuery) -> Result<Option<WhereIs>> {
            self.wheres.set(self.wheres.get() + 1);
            if q.weather == Weather::Snow {
                return Ok(None);
            }
            let (loc, label) = if q.time >= 2000 {
                ("Abigail's Room", "night")
            } else {
                ("Pierre's General Store", "spring")
            };
            Ok(Some(WhereIs {
                npc: npc.into(),
                npc_name: "Abigail".into(),
                location_id: "location:x".into(),
                location_name: loc.into(),
                x: None,
                y: None,
                note: None,
                since: Some(900),
                until: None,
                rule_id: format!("{npc}/{label}"),
                rule_label: label.into(),
                rule_priority: 1,
                festival: None,
                source_url: "https://example.invalid/wiki".into(),
                source_type: SourceType::WikiApi,
                confidence: 0.8,
            }))
        }
        fn meta(&self, key: &str) -> Result<Option<String>> {
            Ok(match key {
                "review_status" => Some("unreviewed".into()),
                "game_name" => Some("Stardew Valley".into()),
                "game" => Some("stardew_valley".into()),
                "pack_version" => Some("0.1.0".into()),
                "schedule_rule_count" => Some("3".into()),
                "image_count" => Some("12".into()),
                "attribution" => Some("Example attribution".into()),
                _ => None,
            })
        }
    }
}
