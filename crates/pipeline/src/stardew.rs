//! Typed Stardew Valley extensions. Mirrors the `$defs` of
//! `schema/stardew.schema.json` (the schema is the source of truth; tests in
//! `tests/schema_types.rs` check the two agree).

use oa_core::{Season, Weather, Weekday};
use serde::{Deserialize, Serialize};

/// Pack-level game id used in `PackDoc::game`.
pub const GAME_ID: &str = "stardew_valley";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Birthday {
    pub season: Season,
    pub day: u8,
}

/// `ext` of an `npc` entity.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NpcExt {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub birthday: Option<Birthday>,
    pub marriageable: bool,
    /// Location entity id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub home: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub address: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub occupation: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub family: Option<Vec<String>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ItemCategory {
    Crop,
    Seed,
    Forage,
    Fish,
    Mineral,
    Gem,
    Cooking,
    Artisan,
    Resource,
    AnimalProduct,
    Tool,
    Fertilizer,
    Flower,
    Fruit,
    Other,
}

impl ItemCategory {
    pub const ALL: [ItemCategory; 15] = [
        Self::Crop,
        Self::Seed,
        Self::Forage,
        Self::Fish,
        Self::Mineral,
        Self::Gem,
        Self::Cooking,
        Self::Artisan,
        Self::Resource,
        Self::AnimalProduct,
        Self::Tool,
        Self::Fertilizer,
        Self::Flower,
        Self::Fruit,
        Self::Other,
    ];
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Crop => "crop",
            Self::Seed => "seed",
            Self::Forage => "forage",
            Self::Fish => "fish",
            Self::Mineral => "mineral",
            Self::Gem => "gem",
            Self::Cooking => "cooking",
            Self::Artisan => "artisan",
            Self::Resource => "resource",
            Self::AnimalProduct => "animal_product",
            Self::Tool => "tool",
            Self::Fertilizer => "fertilizer",
            Self::Flower => "flower",
            Self::Fruit => "fruit",
            Self::Other => "other",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UniversalTaste {
    Love,
    Like,
    Neutral,
    Dislike,
    Hate,
}

impl UniversalTaste {
    pub const ALL: [UniversalTaste; 5] = [
        Self::Love,
        Self::Like,
        Self::Neutral,
        Self::Dislike,
        Self::Hate,
    ];
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Love => "love",
            Self::Like => "like",
            Self::Neutral => "neutral",
            Self::Dislike => "dislike",
            Self::Hate => "hate",
        }
    }
}

/// `ext` of an `item` entity.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ItemExt {
    pub category: ItemCategory,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sell_price: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seasons: Option<Vec<Season>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub grow_days: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub regrows: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub energy: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub universal_taste: Option<UniversalTaste>,
}

/// `ext` of a `location` entity.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LocationExt {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub region: Option<String>,
    /// NPC entity id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub open_time: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub close_time: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub closed_days: Option<Vec<Weekday>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hours_note: Option<String>,
}

/// `data` of a `sold_at` relation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SoldAtData {
    pub price: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seasons: Option<Vec<Season>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub condition: Option<String>,
}

/// `data` of a `found_in` relation.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FoundInData {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seasons: Option<Vec<Season>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub weather: Option<Vec<Weather>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from_time: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to_time: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

/// `data` of a `crafted_from` relation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CraftedFromData {
    pub quantity: u32,
}

/// Map a wiki infobox category ("Vegetable", "Artisan Goods", ...) to the schema enum.
/// `is_crop` = the infobox also has growth/seed data (a "Fruit" crop like Melon).
pub fn category_from_wiki(raw: &str, is_crop: bool) -> ItemCategory {
    let c = raw.trim().to_ascii_lowercase();
    let has = |w: &str| c.contains(w);
    if has("vegetable") || (has("fruit") && is_crop) {
        ItemCategory::Crop
    } else if has("fruit") {
        ItemCategory::Fruit
    } else if has("seed") || has("sapling") {
        ItemCategory::Seed
    } else if has("flower") {
        ItemCategory::Flower
    } else if has("forag") {
        ItemCategory::Forage
    } else if has("fish") {
        ItemCategory::Fish
    } else if has("gem") {
        ItemCategory::Gem
    } else if has("mineral") {
        ItemCategory::Mineral
    } else if has("cook") || has("dish") {
        ItemCategory::Cooking
    } else if has("artisan") {
        ItemCategory::Artisan
    } else if has("animal") {
        ItemCategory::AnimalProduct
    } else if has("fertiliz") {
        ItemCategory::Fertilizer
    } else if has("resource") {
        ItemCategory::Resource
    } else if has("tool") {
        ItemCategory::Tool
    } else if is_crop {
        ItemCategory::Crop
    } else {
        ItemCategory::Other
    }
}
