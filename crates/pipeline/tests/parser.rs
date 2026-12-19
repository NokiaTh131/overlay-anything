//! (d) Wikitext parser + extractors on hand-written fixtures.
//! NOTE: fixtures imitate the wiki's template style; re-verify against live wikitext.

mod common;

use common::fixture;
use oa_pipeline::parse::*;
use oa_pipeline::validate::{FactKind, Schemas};
use serde_json::{json, Value};
use std::collections::BTreeSet;

fn with_prov(mut v: Value) -> Value {
    v["source_url"] = json!("https://stardewvalleywiki.com/Test");
    v["source_type"] = json!("wiki_api");
    v["retrieved_at"] = json!("2026-12-18T12:00:00Z");
    v["confidence"] = json!(0.9);
    v
}

fn assert_valid(ex: &Extracted) {
    let s = Schemas::embedded_stardew().unwrap();
    for (kind, list) in [
        (FactKind::Entity, &ex.entities),
        (FactKind::Relation, &ex.relations),
        (FactKind::Schedule, &ex.schedules),
    ] {
        for v in list {
            s.validate_fact(kind, &with_prov(v.clone()))
                .unwrap_or_else(|e| panic!("{v}: {e:?}"));
        }
    }
}

#[test]
fn villager_infobox() {
    let ex = extract_villager("Abigail", &fixture("wiki/Abigail.wikitext"));
    assert_eq!(ex.entities.len(), 1, "{:?}", ex.notes);
    let e = &ex.entities[0];
    assert_eq!(e["id"], "npc:abigail");
    assert_eq!(e["name"], "Abigail");
    assert_eq!(e["ext"]["birthday"], json!({ "season": "fall", "day": 13 }));
    assert_eq!(e["ext"]["marriageable"], true);
    assert_eq!(e["ext"]["address"], "Pierre's General Store");
    assert_eq!(e["ext"]["home"], "location:pierres_general_store");
    assert_eq!(
        e["ext"]["family"],
        json!(["Caroline (Mother)", "Pierre (Father)"])
    );
    assert_eq!(e["summary"], "Lives in Pelican Town.");
    assert_valid(&ex);
}

#[test]
fn villager_gift_lists() {
    let ex = extract_gifts("npc:abigail", &fixture("wiki/Abigail.wikitext"));
    let by = |pred: &str| -> BTreeSet<String> {
        ex.relations
            .iter()
            .filter(|r| r["predicate"] == pred)
            .map(|r| r["object"].as_str().unwrap().to_string())
            .collect()
    };
    let set = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<BTreeSet<_>>();
    assert_eq!(
        by("gift_loves"),
        set(&[
            "item:amethyst",
            "item:banana_pudding",
            "item:chocolate_cake",
            "item:pufferfish",
            "item:pumpkin"
        ])
    );
    assert_eq!(by("gift_likes"), set(&["item:quartz"]));
    assert_eq!(by("gift_hates"), set(&["item:clay", "item:holly"]));
    assert!(by("gift_neutral").is_empty());
    assert!(by("gift_dislikes").is_empty());
    assert!(ex.relations.iter().all(|r| r["subject"] == "npc:abigail"));
    assert_valid(&ex);
}

#[test]
fn structured_schedule_and_prose() {
    let ex = extract_schedules("npc:abigail", "Abigail", &fixture("wiki/Abigail.wikitext"));
    assert_eq!(ex.schedules.len(), 1, "{:#?}", ex);
    let r = &ex.schedules[0];
    assert_eq!(r["id"], "npc:abigail/spring_mon");
    assert_eq!(r["label"], "spring_Mon");
    assert_eq!(r["priority"], 70);
    assert_eq!(
        r["conditions"],
        json!({ "season": ["spring"], "weekday": ["mon"] })
    );
    let times: Vec<u64> = r["entries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["time"].as_u64().unwrap())
        .collect();
    assert_eq!(times, vec![900, 1330, 1800]);
    assert_eq!(r["entries"][1]["location"], "location:pelican_town");
    assert_eq!(r["entries"][1]["note"], "Walks to the town square.");
    // Rain table has a row without a linked location; Marriage is prose: both go to the LLM.
    let prose = ex.schedule_prose.as_deref().unwrap();
    assert!(prose.contains("Rain") && prose.contains("flute"));
    assert!(prose.contains("After marriage"));
    assert!(!prose.contains("Heart Events"));
    assert_valid(&ex);
}

#[test]
fn whole_villager_page() {
    let ex = extract_villager_page("Abigail", &fixture("wiki/Abigail.wikitext"));
    assert_eq!(ex.entities.len(), 1);
    assert_eq!(ex.relations.len(), 8);
    assert_eq!(ex.schedules.len(), 1);
    assert!(ex.schedule_prose.is_some());
}

#[test]
fn item_infoboxes() {
    let p = extract_item("Parsnip", &fixture("wiki/Parsnip.wikitext"));
    assert_eq!(
        p.entities[0],
        json!({
            "id": "item:parsnip", "kind": "item", "name": "Parsnip",
            "ext": { "category": "crop", "sell_price": 35, "seasons": ["spring"], "grow_days": 4, "energy": 10 }
        })
    );
    assert_valid(&p);
    let b = extract_item("Blueberry", &fixture("wiki/Blueberry.wikitext"));
    assert_eq!(
        b.entities[0]["ext"],
        json!({ "category": "crop", "sell_price": 50, "seasons": ["summer"], "grow_days": 13, "regrows": true })
    );
    let a = extract_item("Amethyst", &fixture("wiki/Amethyst.wikitext"));
    assert_eq!(
        a.entities[0]["ext"],
        json!({ "category": "gem", "sell_price": 100 })
    );
    assert_valid(&a);
}

#[test]
fn missing_infobox_is_a_note_not_a_panic() {
    let ex = extract_villager("Nobody", "Just text, {{unclosed");
    assert!(ex.entities.is_empty());
    assert_eq!(ex.notes.len(), 1);
    let ex = extract_item("Nothing", "");
    assert!(ex.entities.is_empty());
}

#[test]
fn sections_nest() {
    let s = sections(&fixture("wiki/Abigail.wikitext"));
    let titles: Vec<(usize, &str)> = s.iter().map(|s| (s.level, s.title.as_str())).collect();
    assert_eq!(&titles[..3], &[(2, "Gifts"), (3, "Love"), (3, "Like")]);
    let gifts = &s[0];
    assert!(gifts.body.contains("===Hate===") && !gifts.body.contains("==Schedule=="));
}

/// Shapes copied from the live wiki (December 2026).
#[test]
fn current_wiki_formats() {
    use oa_pipeline::parse::{extract_gifts, extract_item, extract_villager};
    let v = extract_villager(
        "Abigail",
        "{{Infobox villager\n|birthday  = {{Season|Fall|13}}\n|address   = [[Pierre's General Store]]\n|family    = {{NPC|Pierre|Father}}{{NPC|Caroline|Mother}}\n|marriage  = Yes\n}}\n'''Abigail''' is a villager.",
    );
    let ext = &v.entities[0]["ext"];
    assert_eq!(ext["birthday"]["day"], 13, "{v:?}");
    assert_eq!(ext["family"], serde_json::json!(["Pierre", "Caroline"]));

    let pizza = extract_item(
        "Pizza",
        "<onlyinclude>{{{{{1|Infobox cooking}}}\n|name = Pizza\n|sellprice = 300\n}}</onlyinclude>\n'''Pizza''' is a [[Cooking|cooked dish]].",
    );
    assert_eq!(pizza.entities[0]["ext"]["category"], "cooking", "{pizza:?}");
    let parsnip = extract_item(
        "Parsnip",
        "{{Infobox\n|eng = Parsnip\n|sellprice = 35\n}}\nThe '''Parsnip''' is a [[Vegetables|vegetable]] [[Crops|crop]] that grows.",
    );
    assert_eq!(parsnip.entities[0]["ext"]["category"], "crop");
    let gem = extract_item(
        "Ruby",
        "{{Infobox\n|eng = Ruby\n}}\nThe '''Ruby''' is a [[Minerals|gem]] found in the mines.",
    );
    assert_eq!(gem.entities[0]["ext"]["category"], "gem");

    let gifts = extract_gifts(
        "npc:alex",
        "==Gifts==\n===Love===\n{|class=\"wikitable\"\n|-\n|[[File:Alex Happy.png|48px|center]]\n|colspan=\"4\"| All [[Friendship#Universal Loves|Universal Loves]]\n|-\n|[[File:Complete Breakfast.png|center]]\n|[[Complete Breakfast]]\n|{{Description|Complete Breakfast}}\n|[[Cooking]]\n|{{Name|Fried Egg|1}}{{Name|Milk|1}}\n|}\n",
    );
    let objs: Vec<&str> = gifts
        .relations
        .iter()
        .map(|r| r["object"].as_str().unwrap())
        .collect();
    assert_eq!(objs, ["item:complete_breakfast"]);
    // Only the universal row: the "except ..." links are not gifts.
    let none = extract_gifts(
        "npc:sam",
        "==Gifts==\n===Neutral===\n{| class=\"wikitable\"\n|-\n| [[File:Sam.png|48px|center]]\n| colspan=\"3\"| All [[Fruits|Fruit]] (except [[Cactus Fruit]])\n|}\n",
    );
    assert!(none.relations.is_empty(), "{none:?}");
}
