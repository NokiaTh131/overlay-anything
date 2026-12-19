//! get / relations / meta / schedule_rules / where_is over a synthetic pack.
mod common;

use oa_core::{Direction, EntityKind, Error, Pack, Predicate, Season, Weather, WhereIsQuery};

fn pack() -> (common::TempPack, Pack) {
    let tmp = common::compile_temp(&common::small_doc(), "api");
    let pack = Pack::open(&tmp.0).expect("open");
    (tmp, pack)
}

#[test]
fn get_round_trips() {
    let (_t, p) = pack();
    let doc = common::small_doc();
    for e in &doc.entities {
        assert_eq!(p.get(&e.id).unwrap().as_ref(), Some(e), "{}", e.id);
    }
    assert_eq!(p.get("npc:nobody").unwrap(), None);
}

#[test]
fn meta_and_stats() {
    let (_t, p) = pack();
    assert_eq!(p.meta("game").unwrap().as_deref(), Some("test_game"));
    assert_eq!(
        p.meta("review_status").unwrap().as_deref(),
        Some("unreviewed")
    );
    assert_eq!(p.meta("nope").unwrap(), None);
    assert!(p
        .meta_all()
        .unwrap()
        .iter()
        .any(|(k, _)| k == "pack_version"));
    let s = p.stats().unwrap();
    assert_eq!(
        s.total_entities(),
        common::small_doc().entities.len() as u64
    );
    assert_eq!(s.entities[0], (EntityKind::Npc, 3));
    assert_eq!((s.relations, s.schedule_rules, s.festivals), (6, 4, 1));
}

#[test]
fn relations_both_directions() {
    let (_t, p) = pack();
    let r = p.relations("npc:abigail").unwrap();
    assert_eq!(r.len(), 3);
    assert!(r.iter().all(|x| x.direction == Direction::Out));
    assert_eq!(r[0].predicate, Predicate::GiftLoves);
    assert_eq!(r[0].other_name, "Amethyst");
    assert_eq!(r[0].label(), "Loves");

    let r = p.relations("location:pierres_general_store").unwrap();
    assert_eq!(r.len(), 3);
    assert!(r.iter().all(|x| x.direction == Direction::In));
    let sold = r.iter().find(|x| x.predicate == Predicate::SoldAt).unwrap();
    assert_eq!(
        (sold.other_id.as_str(), sold.other_kind, sold.label()),
        ("item:parsnip_seeds", EntityKind::Item, "Sells")
    );
    assert_eq!(sold.data["price"], 20);

    let r = p.relations("item:pumpkin").unwrap();
    assert_eq!(r.len(), 2);
    assert!(r
        .iter()
        .any(|x| x.label() == "Loved by" && x.other_name == "Abigail"));
    assert!(r
        .iter()
        .any(|x| x.label() == "Used in" && x.data["quantity"] == 1));
    assert!(p.relations("npc:nobody").unwrap().is_empty());
}

#[test]
fn schedule_rules_sorted() {
    let (_t, p) = pack();
    let r = p.schedule_rules("npc:abigail").unwrap();
    let pr: Vec<u32> = r.iter().map(|x| x.priority).collect();
    assert_eq!(pr, vec![10, 50, 70, 130]);
    assert_eq!(p.schedule_rules("Abigail").unwrap().len(), 4);
    assert!(p.schedule_rules("npc:pierre").unwrap().is_empty());
}

fn wq(season: Season, day: u8, time: u16, weather: Weather) -> WhereIsQuery {
    WhereIsQuery {
        season,
        day,
        time,
        weather,
        hearts: None,
        year: None,
    }
}

#[test]
fn where_is_end_to_end() {
    let (_t, p) = pack();
    // Spring 1 (Mon) 11:00 sunny -> spring_mon, mountain.
    let w = p
        .where_is("npc:abigail", Season::Spring, 1, 1100, Weather::Sun)
        .unwrap()
        .unwrap();
    assert_eq!(
        (
            w.location_id.as_str(),
            w.rule_label.as_str(),
            w.rule_priority
        ),
        ("location:mountain", "spring_mon", 70)
    );
    assert_eq!(
        (
            w.since,
            w.until,
            w.location_name.as_str(),
            w.npc_name.as_str()
        ),
        (Some(1000), Some(1700), "Mountain", "Abigail")
    );
    assert_eq!((w.x, w.y), (Some(10), Some(20)));
    assert!(w.source_url.starts_with("https://"));
    assert_eq!(w.festival, None);

    // By name, storm counts as rain.
    let w = p
        .where_is("Abigail", Season::Summer, 3, 1500, Weather::Storm)
        .unwrap()
        .unwrap();
    assert_eq!(
        (w.location_name.as_str(), w.rule_id.as_str()),
        ("Museum", "npc:abigail/rain")
    );

    // Festival day beats rain.
    let w = p
        .where_is("abigail", Season::Spring, 13, 1000, Weather::Rain)
        .unwrap()
        .unwrap();
    assert_eq!(
        (w.location_id.as_str(), w.festival.as_deref()),
        ("location:town_square", Some("festival:egg_festival"))
    );

    // Before the first entry: at home (ext.home).
    let w = p
        .where_is_with("npc:abigail", &wq(Season::Fall, 2, 700, Weather::Sun))
        .unwrap()
        .unwrap();
    assert_eq!(
        (
            w.location_id.as_str(),
            w.since,
            w.until,
            w.rule_label.as_str()
        ),
        ("location:pierres_general_store", None, Some(900), "default")
    );
    assert_eq!(w.location_name, "Pierre's General Store");

    // After midnight.
    let w = p
        .where_is_with("npc:abigail", &wq(Season::Fall, 2, 130, Weather::Sun))
        .unwrap()
        .unwrap();
    assert_eq!(w.location_id, "location:saloon");
}

#[test]
fn where_is_errors() {
    let (_t, p) = pack();
    assert!(matches!(
        p.where_is("npc:nobody", Season::Spring, 1, 900, Weather::Sun),
        Err(Error::NotFound(_))
    ));
    // An item is not an NPC.
    assert!(matches!(
        p.where_is("item:quartz", Season::Spring, 1, 900, Weather::Sun),
        Err(Error::NotFound(_))
    ));
    // Known NPC without rules.
    assert_eq!(
        p.where_is("npc:gus", Season::Spring, 1, 900, Weather::Sun)
            .unwrap(),
        None
    );
}

#[test]
fn open_rejects_wrong_version_and_missing_file() {
    let tmp = common::compile_temp(&common::small_doc(), "ver");
    {
        let c = rusqlite::Connection::open(&tmp.0).unwrap();
        c.execute_batch("PRAGMA user_version = 99").unwrap();
    }
    assert!(matches!(
        Pack::open(&tmp.0),
        Err(Error::Version { found: 99, .. })
    ));
    assert!(Pack::open(std::path::Path::new("/nonexistent/x.sqlite")).is_err());
}

#[test]
fn pack_is_read_only() {
    let (t, p) = pack();
    drop(p);
    let meta = std::fs::metadata(&t.0).unwrap().modified().unwrap();
    let p = Pack::open(&t.0).unwrap();
    for _ in 0..10 {
        p.search("pierre", 5).unwrap();
    }
    drop(p);
    assert_eq!(std::fs::metadata(&t.0).unwrap().modified().unwrap(), meta);
}

#[test]
fn images_are_stored_by_entity_id() {
    let doc = common::small_doc();
    let tmp = common::compile_temp(&doc, "images");
    let id = doc.entities[0].id.clone();
    let dir = tmp.0.with_extension("images");
    std::fs::create_dir_all(&dir).unwrap();
    let png = b"\x89PNG\r\n\x1a\nfake".to_vec();
    std::fs::write(dir.join(oa_core::pack::image_file_name(&id)), &png).unwrap();
    std::fs::write(dir.join("npc__not_in_pack.png"), &png).unwrap();
    std::fs::write(
        dir.join(oa_core::pack::image_file_name(&doc.entities[1].id)),
        b"GIF89a",
    )
    .unwrap();
    let n = oa_core::pack::add_images(&doc, &tmp.0, &dir).unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(n, 1, "only the PNG of a known entity");
    let p = Pack::open(&tmp.0).unwrap();
    assert_eq!(p.image(&id).unwrap(), Some(png));
    assert_eq!(p.image(&doc.entities[1].id).unwrap(), None);
    assert_eq!(p.meta("image_count").unwrap().as_deref(), Some("1"));
    assert_eq!(oa_core::pack::image_file_name("item:a/b"), "item__a--b.png");
}
