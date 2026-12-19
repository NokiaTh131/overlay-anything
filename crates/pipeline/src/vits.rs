//! Village in the Shade importer: turns the JSON data of KrisCris's open-source
//! guide (https://github.com/KrisCris/village-in-the-shade-guide) into a pack.
//!
//! That site is not a MediaWiki wiki, so this reads its repo's generated data
//! files instead of fetching pages. Pinned to one commit and game build so the
//! pack never changes by surprise; rebuild by checking out a newer commit.
//!
//! Licence: the site's curation and translations are CC BY-NC-SA 4.0; the game
//! data itself belongs to Nippon Ichi Software. The pack is for personal use
//! and every fact links the site page it came from.

use crate::util::slugify;
use oa_core::{Entity, EntityKind, PackDoc, Predicate, Provenance, Relation, SourceType};
use serde_json::{json, Map, Value};
use std::collections::{HashMap, HashSet};
use std::path::Path;

pub const GAME_ID: &str = "village_in_the_shade";
/// The repo commit the pack was built from (2026-12-02).
pub const PINNED_COMMIT: &str = "a07bb2f7efab30602251ccd052503675707a6267";
pub const BUILD: &str = "build-25640656";
const RETRIEVED_AT: &str = "2026-12-02T04:34:22Z";
const SITE: &str = "https://kriscris.github.io/village-in-the-shade-guide/en/";
const CONFIDENCE: f32 = 0.9;

/// Report of what the import kept and skipped.
#[derive(Debug, Default)]
pub struct ImportReport {
    pub skipped: Vec<String>,
    /// (pack entity id, guide item id) for every picture the entity can use.
    pub icons: Vec<(String, String)>,
}

/// The guide's icon for an item id, if it has one.
pub fn icon_path(repo: &Path, item_id: &str) -> std::path::PathBuf {
    repo.join("public/icons/generated/items")
        .join(format!("{item_id}.webp"))
}

fn read(path: &Path) -> Result<Value, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    serde_json::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))
}

fn rows(v: &Value) -> &[Value] {
    v.as_array().map(Vec::as_slice).unwrap_or_default()
}

fn s<'a>(v: &'a Value, key: &str) -> &'a str {
    v.get(key).and_then(Value::as_str).unwrap_or_default()
}

fn en_name(v: &Value) -> Option<String> {
    let n = v["name"]["translations"]["en"].as_str()?.trim();
    (!n.is_empty()).then(|| n.to_owned())
}

/// Japanese and Chinese names, searchable as aliases.
fn cjk_aliases(v: &Value, en: &str) -> Vec<String> {
    let t = &v["name"]["translations"];
    let mut out: Vec<String> = Vec::new();
    for lang in ["ja", "zh-CN", "zh-TW"] {
        if let Some(a) = t[lang].as_str().map(str::trim) {
            if !a.is_empty() && a != en && !out.iter().any(|x| x == a) {
                out.push(a.to_owned());
            }
        }
    }
    out
}

fn prov(kind_dir: &str, id: &str) -> Provenance {
    Provenance {
        source_url: format!("{SITE}data/{kind_dir}/{id}/"),
        source_type: SourceType::GameData,
        retrieved_at: RETRIEVED_AT.into(),
        confidence: CONFIDENCE,
    }
}

/// `ITEM_ID_CROPS_CARROT` -> `crops_carrot`.
fn short_id(id: &str, prefix: &str) -> String {
    slugify(id.strip_prefix(prefix).unwrap_or(id))
}

/// `ITEM_CATEGORY_WILD_VEGETABLE` -> `Wild vegetable`.
fn humanize_category(id: &str) -> String {
    let rest = id
        .strip_prefix("ITEM_CATEGORY_")
        .or_else(|| id.strip_prefix("ITEM_"))
        .unwrap_or(id)
        .to_lowercase()
        .replace('_', " ");
    let mut c = rest.chars();
    c.next()
        .map(|f| f.to_uppercase().chain(c).collect())
        .unwrap_or_default()
}

fn season(s: &str) -> &str {
    if s == "autumn" {
        "fall"
    } else {
        s
    }
}

fn seasons(v: &Value) -> Vec<Value> {
    rows(v)
        .iter()
        .filter_map(Value::as_str)
        .map(|x| Value::from(season(x)))
        .collect()
}

/// Flattens the site's i18n catalog: Chinese source text -> English.
fn catalog(repo: &Path) -> Result<HashMap<String, String>, String> {
    fn walk(v: &Value, out: &mut HashMap<String, String>) {
        if let Value::Object(m) = v {
            for (k, v) in m {
                match v {
                    Value::String(s) if !s.is_empty() => {
                        out.insert(k.clone(), s.clone());
                    }
                    _ => walk(v, out),
                }
            }
        }
    }
    let mut out = HashMap::new();
    walk(&read(&repo.join("src/i18n/catalogs/en.json"))?, &mut out);
    Ok(out)
}

/// Build the pack from a checkout of the guide's repo.
pub fn import(repo: &Path) -> Result<(PackDoc, ImportReport), String> {
    let dir = repo.join("data/generated").join(BUILD).join("entities");
    let load = |f: &str| read(&dir.join(f));
    let items = load("items.json")?;
    let crops = load("crops.json")?;
    let chars = load("characters.json")?;
    let cooking = load("cooking-recipes.json")?;
    let crafting = load("craft-recipes.json")?;
    let offers = load("store-offers.json")?;
    let en = catalog(repo)?;
    let mut report = ImportReport::default();

    let mut entities: Vec<Entity> = Vec::new();
    let mut relations: Vec<Relation> = Vec::new();
    // Source item id -> (pack id, English name).
    let mut item_ids: HashMap<String, (String, String)> = HashMap::new();

    for it in rows(&items) {
        let src = s(it, "id");
        let Some(name) = en_name(it) else {
            report.skipped.push(format!("item {src}: no English name"));
            continue;
        };
        let id = format!("item:{}", short_id(src, "ITEM_ID_"));
        report.icons.push((id.clone(), src.to_string()));
        let mut ext = Map::new();
        ext.insert(
            "category".into(),
            humanize_category(s(it, "category_id")).into(),
        );
        for key in ["buy_price", "sell_price"] {
            if let Some(p) = it[key].as_u64().filter(|p| *p > 0) {
                ext.insert(key.into(), p.into());
            }
        }
        let summary = it["description_translations"]["en"]
            .as_str()
            .map(|d| d.split_whitespace().collect::<Vec<_>>().join(" "))
            .filter(|d| !d.is_empty());
        item_ids.insert(src.to_owned(), (id.clone(), name.clone()));
        entities.push(Entity {
            id,
            kind: EntityKind::Item,
            aliases: cjk_aliases(it, &name),
            name,
            summary,
            ext: Value::Object(ext),
            provenance: prov("items", src),
        });
    }
    let index: HashMap<String, usize> = entities
        .iter()
        .enumerate()
        .map(|(i, e)| (e.id.clone(), i))
        .collect();
    let item = |src: &str| item_ids.get(src).cloned();

    // Crops: growth facts go on the seed items, seasons on the harvest too.
    for c in rows(&crops) {
        let sea = seasons(&c["seasons"]);
        let mut grow = Map::new();
        if let Some(d) = c["growth_days"].as_u64() {
            grow.insert("grow_days".into(), d.into());
        }
        if let Some(d) = c["regrow_days"].as_u64() {
            grow.insert("regrow_days".into(), d.into());
        }
        if !sea.is_empty() {
            grow.insert("seasons".into(), sea.clone().into());
        }
        for (list, fields) in [("seed_item_ids", &grow), ("harvest_item_ids", &Map::new())] {
            for src in rows(&c[list]).iter().filter_map(Value::as_str) {
                let Some((id, _)) = item(src) else { continue };
                let ext = entities[index[&id]].ext.as_object_mut().expect("object");
                for (k, v) in fields {
                    ext.entry(k.clone()).or_insert(v.clone());
                }
                if !sea.is_empty() {
                    ext.entry("seasons").or_insert(sea.clone().into());
                }
            }
        }
    }

    // Villagers (characters without an English name are story-only).
    for ch in rows(&chars) {
        let src = s(ch, "id");
        let Some(name) = en_name(ch) else {
            report
                .skipped
                .push(format!("character {src}: no English name"));
            continue;
        };
        let id = format!("npc:{}", slugify(&name));
        let mut ext = Map::new();
        let mut summary = None;
        if let (Some(day), Some(sea)) =
            (ch["birthday_day"].as_u64(), ch["birthday_season"].as_str())
        {
            let sea = season(sea);
            ext.insert("birthday".into(), json!({"day": day, "season": sea}));
            let mut t = sea.chars();
            let sea_cap: String = t
                .next()
                .map(|f| f.to_uppercase().chain(t).collect())
                .unwrap_or_default();
            summary = Some(format!("Birthday: {sea_cap} {day}."));
        }
        for g in rows(&ch["gift_items"]) {
            let gsrc = s(g, "item_id");
            let predicate = match g["preference"].as_i64() {
                Some(p) if p > 0 => Predicate::GiftLikes,
                Some(p) if p < 0 => Predicate::GiftDislikes,
                _ => continue,
            };
            match item(gsrc) {
                Some((obj, _)) => relations.push(Relation {
                    subject: id.clone(),
                    predicate,
                    object: obj,
                    data: Value::Null,
                    provenance: prov("characters", src),
                }),
                None => report
                    .skipped
                    .push(format!("{name} gift {gsrc}: unknown item")),
            }
        }
        entities.push(Entity {
            id,
            kind: EntityKind::Npc,
            aliases: cjk_aliases(ch, &name),
            name,
            summary,
            ext: Value::Object(ext),
            provenance: prov("characters", src),
        });
    }

    // Recipes: ingredients (crafted_from) and output (produces).
    for (list, kind_dir, label) in [
        (&cooking, "cooking-recipes", "Cooking"),
        (&crafting, "craft-recipes", "Crafting"),
    ] {
        for r in rows(list) {
            let src = s(r, "id");
            let Some(name) = en_name(r) else {
                report
                    .skipped
                    .push(format!("recipe {src}: no English name"));
                continue;
            };
            let id = match label {
                "Cooking" => format!("recipe:cooking_{}", short_id(src, "COOKING_ID_")),
                _ => format!("recipe:craft_{}", short_id(src, "CRAFT_")),
            };
            let mut ext = Map::new();
            ext.insert("type".into(), label.into());
            if let Some((_, machine)) = r["machine_id"].as_str().and_then(item) {
                ext.insert("made_at".into(), machine.into());
            }
            let p = prov(kind_dir, src);
            let mut push = |predicate, obj: String, data: Value| {
                relations.push(Relation {
                    subject: id.clone(),
                    predicate,
                    object: obj,
                    data,
                    provenance: p.clone(),
                })
            };
            let mut ok = true;
            for i in rows(&r["inputs"]) {
                match item(s(i, "item_id")) {
                    Some((obj, _)) => push(
                        Predicate::CraftedFrom,
                        obj,
                        json!({"quantity": i["quantity"]}),
                    ),
                    None => ok = false,
                }
            }
            for opt in rows(&r["ingredient_options"]) {
                let alts: Vec<String> = rows(&opt["item_ids"])
                    .iter()
                    .filter_map(Value::as_str)
                    .filter(|a| *a != s(opt, "default_item_id"))
                    .filter_map(|a| item(a).map(|x| x.1))
                    .collect();
                match item(s(opt, "default_item_id")) {
                    Some((obj, _)) => {
                        let mut data = json!({"quantity": opt["quantity"]});
                        if !alts.is_empty() {
                            data["or"] = alts.join(", ").into();
                        }
                        push(Predicate::CraftedFrom, obj, data);
                    }
                    None => ok = false,
                }
            }
            // Recipes show their dish's icon, as the guide does.
            report
                .icons
                .push((id.clone(), s(&r["output"], "item_id").to_string()));
            match item(s(&r["output"], "item_id")) {
                Some((obj, _)) => push(Predicate::Produces, obj, Value::Null),
                None => ok = false,
            }
            if !ok {
                report
                    .skipped
                    .push(format!("recipe {src}: some items unknown (kept the rest)"));
            }
            entities.push(Entity {
                id,
                kind: EntityKind::Recipe,
                aliases: cjk_aliases(r, &name),
                name,
                summary: None,
                ext: Value::Object(ext),
                provenance: prov(kind_dir, src),
            });
        }
    }

    // Shops: one location per store name, one sold_at per item and store.
    let mut shops: HashMap<String, String> = HashMap::new();
    let mut seen: HashSet<(String, String)> = HashSet::new();
    for o in rows(&offers) {
        let loc_zh = s(o, "location");
        let isrc = s(o, "item_id");
        let Some((obj, _)) = item(isrc) else {
            report
                .skipped
                .push(format!("offer {}: unknown item {isrc}", s(o, "id")));
            continue;
        };
        let Some(loc_en) = en.get(loc_zh) else {
            report.skipped.push(format!(
                "offer {}: no English name for shop {loc_zh}",
                s(o, "id")
            ));
            continue;
        };
        let loc_id = format!("location:{}", slugify(loc_en));
        if !shops.contains_key(&loc_id) {
            shops.insert(loc_id.clone(), loc_en.clone());
            entities.push(Entity {
                id: loc_id.clone(),
                kind: EntityKind::Location,
                name: loc_en.clone(),
                aliases: vec![loc_zh.to_owned()],
                summary: Some("Shop".into()),
                ext: Value::Null,
                provenance: Provenance {
                    source_url: SITE.into(),
                    ..prov("items", isrc)
                },
            });
        }
        if !seen.insert((obj.clone(), loc_id.clone())) {
            continue;
        }
        let mut data = Map::new();
        let price = entities[index[&obj]].ext["buy_price"].clone();
        if !price.is_null() {
            data.insert("price".into(), price);
        }
        let sea = seasons(&o["seasons"]);
        if !sea.is_empty() {
            data.insert("seasons".into(), sea.into());
        }
        // Only conditions the site translated; Chinese text would show as boxes.
        let conds: Vec<Value> = rows(&o["conditions"])
            .iter()
            .filter_map(Value::as_str)
            .filter_map(|c| en.get(c).cloned().map(Value::from))
            .collect();
        if !conds.is_empty() {
            data.insert("conditions".into(), conds.into());
        }
        relations.push(Relation {
            subject: obj,
            predicate: Predicate::SoldAt,
            object: loc_id,
            data: Value::Object(data),
            provenance: prov("items", isrc),
        });
    }

    let doc = PackDoc {
        schema_version: oa_core::SCHEMA_VERSION,
        game: GAME_ID.into(),
        game_name: "Village in the Shade".into(),
        pack_version: format!("0.1.0+{BUILD}"),
        data_license: "CC-BY-NC-SA-4.0".into(),
        attribution: "Source: Village in the Shade Wiki by _connlost (https://kriscris.github.io/village-in-the-shade-guide/), \
                      licensed CC BY-NC-SA 4.0. Game data belongs to Nippon Ichi Software, Inc. \
                      Personal use only; not affiliated."
            .into(),
        review_status: "unreviewed".into(),
        accent: Some("#33658A".into()),
        entities,
        relations,
        schedules: Vec::new(),
        festivals: Vec::new(),
    };
    Ok((doc, report))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(dir: &Path, rel: &str, v: Value) {
        let p = dir.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, v.to_string()).unwrap();
    }

    fn name(en: &str, ja: &str) -> Value {
        json!({"translations": {"en": en, "ja": ja}})
    }

    #[test]
    fn imports_a_tiny_repo() {
        let dir = std::env::temp_dir().join(format!("oa-vits-{}", std::process::id()));
        let e = format!("data/generated/{BUILD}/entities/");
        write(
            &dir,
            &format!("{e}items.json"),
            json!([
                {"id": "ITEM_ID_CROPS_CARROT", "name": name("Carrot", "ニンジン"), "category_id": "ITEM_CATEGORY_CROPS",
                 "buy_price": 0, "sell_price": 40, "description_translations": {"en": "An orange\nroot."}},
                {"id": "ITEM_ID_SEED_CARROT", "name": name("Carrot Seeds", "ニンジンの種"), "category_id": "ITEM_CATEGORY_SEEDING",
                 "buy_price": 20, "sell_price": 0},
                {"id": "ITEM_ID_COOKING_001", "name": name("Carrot Soup", "スープ"), "category_id": "ITEM_CATEGORY_COOKING"},
                {"id": "ITEM_ID_EGG_A", "name": name("Chicken Egg", "卵"), "category_id": "ITEM_CATEGORY_LIVESTOCK_PRODUCT"},
                {"id": "ITEM_ID_EGG_B", "name": name("Duck Egg", "卵2"), "category_id": "ITEM_CATEGORY_LIVESTOCK_PRODUCT"}
            ]),
        );
        write(
            &dir,
            &format!("{e}crops.json"),
            json!([
                {"id": "CROPS_ID_CARROT", "growth_days": 5, "regrow_days": null, "seasons": ["spring", "autumn"],
                 "seed_item_ids": ["ITEM_ID_SEED_CARROT"], "harvest_item_ids": ["ITEM_ID_CROPS_CARROT"]}
            ]),
        );
        write(
            &dir,
            &format!("{e}characters.json"),
            json!([
                {"id": "CHARA_ID_BOY", "name": name("Sumire", "スミレ"), "birthday_day": 21, "birthday_season": "spring",
                 "gift_items": [{"item_id": "ITEM_ID_COOKING_001", "preference": 1},
                                {"item_id": "ITEM_ID_CROPS_CARROT", "preference": -1},
                                {"item_id": "ITEM_ID_MISSING", "preference": 1}]},
                {"id": "CHARA_ID_GHOST", "name": name("", "")}
            ]),
        );
        write(
            &dir,
            &format!("{e}cooking-recipes.json"),
            json!([
                {"id": "COOKING_ID_001", "name": name("Carrot Soup", "スープ"), "machine_id": null,
                 "inputs": [{"item_id": "ITEM_ID_CROPS_CARROT", "quantity": 2}],
                 "ingredient_options": [{"default_item_id": "ITEM_ID_EGG_A", "item_ids": ["ITEM_ID_EGG_A", "ITEM_ID_EGG_B"], "quantity": 1}],
                 "output": {"item_id": "ITEM_ID_COOKING_001", "quantity": 1}}
            ]),
        );
        write(&dir, &format!("{e}craft-recipes.json"), json!([]));
        write(
            &dir,
            &format!("{e}store-offers.json"),
            json!([
                {"id": "S1", "item_id": "ITEM_ID_SEED_CARROT", "location": "田上杂货店", "seasons": ["spring"], "conditions": ["第一年夏起", "未翻译"]},
                {"id": "S2", "item_id": "ITEM_ID_SEED_CARROT", "location": "田上杂货店", "seasons": [], "conditions": []},
                {"id": "S3", "item_id": "ITEM_ID_SEED_CARROT", "location": "无名", "seasons": [], "conditions": []}
            ]),
        );
        write(
            &dir,
            "src/i18n/catalogs/en.json",
            json!({"a": {"田上杂货店": "Tagami General Store", "第一年夏起": "From summer of Year 1"}}),
        );

        let (doc, report) = import(&dir).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        oa_core::pack::check_integrity(&doc).unwrap();
        let schemas = crate::validate::Schemas::for_game(None, GAME_ID).unwrap();
        crate::validate::validate_pack_value(&schemas, &serde_json::to_value(&doc).unwrap())
            .unwrap();

        let get = |id: &str| doc.entities.iter().find(|e| e.id == id).unwrap();
        let carrot = get("item:crops_carrot");
        assert_eq!(carrot.summary.as_deref(), Some("An orange root."));
        assert_eq!(carrot.aliases, vec!["ニンジン"]);
        assert_eq!(carrot.ext["seasons"], json!(["spring", "fall"]));
        assert!(carrot.ext.get("buy_price").is_none(), "zero prices dropped");
        assert_eq!(get("item:seed_carrot").ext["grow_days"], 5);
        assert_eq!(
            get("npc:sumire").summary.as_deref(),
            Some("Birthday: Spring 21.")
        );
        assert!(
            doc.entities.iter().all(|e| !e.name.is_empty()),
            "nameless ghost skipped"
        );
        let rel = |p: Predicate| doc.relations.iter().filter(move |r| r.predicate == p);
        assert_eq!(rel(Predicate::GiftLikes).count(), 1);
        assert_eq!(rel(Predicate::GiftDislikes).count(), 1);
        let egg = rel(Predicate::CraftedFrom)
            .find(|r| r.object == "item:egg_a")
            .unwrap();
        assert_eq!(egg.data["or"], "Duck Egg");
        assert_eq!(rel(Predicate::Produces).count(), 1);
        let sold: Vec<_> = rel(Predicate::SoldAt).collect();
        assert_eq!(
            sold.len(),
            1,
            "duplicate offer and untranslated shop dropped"
        );
        assert_eq!(sold[0].object, "location:tagami_general_store");
        assert_eq!(sold[0].data["price"], 20);
        assert_eq!(sold[0].data["conditions"], json!(["From summer of Year 1"]));
        assert!(report.skipped.iter().any(|s| s.contains("ITEM_ID_MISSING")));
        assert!(report
            .icons
            .contains(&("item:crops_carrot".into(), "ITEM_ID_CROPS_CARROT".into())));
        assert!(report
            .icons
            .iter()
            .any(|(id, src)| id.starts_with("recipe:") && src == "ITEM_ID_COOKING_001"));
        assert!(report.skipped.iter().any(|s| s.contains("无名")));
    }
}
