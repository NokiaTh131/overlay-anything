//! Schema types. These mirror `schema/base.schema.json` exactly; the pipeline
//! crate has tests that check the two agree (round-trip + enum sets).
//!
//! Per-game extension fields live in `ext` as raw JSON so this crate stays
//! game-agnostic. Typed extension structs for a game live in that game's
//! pipeline module (see `oa_pipeline::stardew`).

use serde::{Deserialize, Serialize};

/// Current pack schema version. Bump on breaking changes.
pub const SCHEMA_VERSION: u32 = 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SourceType {
    GameData,
    WikiApi,
    LlmExtracted,
}

impl SourceType {
    pub const ALL: [SourceType; 3] = [Self::GameData, Self::WikiApi, Self::LlmExtracted];
    pub fn as_str(self) -> &'static str {
        match self {
            Self::GameData => "game_data",
            Self::WikiApi => "wiki_api",
            Self::LlmExtracted => "llm_extracted",
        }
    }
}

/// Where a fact came from. Flattened into every fact.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Provenance {
    pub source_url: String,
    pub source_type: SourceType,
    /// RFC 3339 date-time (UTC).
    pub retrieved_at: String,
    /// 0.0 ..= 1.0
    pub confidence: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EntityKind {
    Npc,
    Item,
    Location,
    Recipe,
    Quest,
}

impl EntityKind {
    pub const ALL: [EntityKind; 5] = [
        Self::Npc,
        Self::Item,
        Self::Location,
        Self::Recipe,
        Self::Quest,
    ];
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Npc => "npc",
            Self::Item => "item",
            Self::Location => "location",
            Self::Recipe => "recipe",
            Self::Quest => "quest",
        }
    }
    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|k| k.as_str() == s)
    }
    /// Tie-break order for search ranking (lower ranks first).
    pub fn rank(self) -> u8 {
        match self {
            Self::Npc => 0,
            Self::Item => 1,
            Self::Location => 2,
            Self::Recipe => 3,
            Self::Quest => 4,
        }
    }
}

/// (No `deny_unknown_fields` here: serde does not support it together with
/// `flatten`; unknown keys are rejected by the flattened `Provenance` instead.)
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Entity {
    /// Stable slug, e.g. `npc:abigail`, `item:parsnip`.
    pub id: String,
    pub kind: EntityKind,
    pub name: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub aliases: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    /// Per-game typed extension (validated by the game's JSON Schema).
    #[serde(default, skip_serializing_if = "is_empty_object")]
    pub ext: serde_json::Value,
    #[serde(flatten)]
    pub provenance: Provenance,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Predicate {
    /// item -> location (shop). data: price, seasons, conditions
    SoldAt,
    /// item -> npc/monster
    DroppedBy,
    /// recipe -> item (ingredient). data: quantity
    CraftedFrom,
    /// recipe -> item (output)
    Produces,
    /// npc -> item
    GiftLoves,
    GiftLikes,
    GiftNeutral,
    GiftDislikes,
    GiftHates,
    /// item -> location. data: seasons, weather, time
    FoundIn,
    /// npc -> location
    LivesAt,
    /// npc -> location
    Runs,
}

impl Predicate {
    pub const ALL: [Predicate; 12] = [
        Self::SoldAt,
        Self::DroppedBy,
        Self::CraftedFrom,
        Self::Produces,
        Self::GiftLoves,
        Self::GiftLikes,
        Self::GiftNeutral,
        Self::GiftDislikes,
        Self::GiftHates,
        Self::FoundIn,
        Self::LivesAt,
        Self::Runs,
    ];
    pub fn as_str(self) -> &'static str {
        match self {
            Self::SoldAt => "sold_at",
            Self::DroppedBy => "dropped_by",
            Self::CraftedFrom => "crafted_from",
            Self::Produces => "produces",
            Self::GiftLoves => "gift_loves",
            Self::GiftLikes => "gift_likes",
            Self::GiftNeutral => "gift_neutral",
            Self::GiftDislikes => "gift_dislikes",
            Self::GiftHates => "gift_hates",
            Self::FoundIn => "found_in",
            Self::LivesAt => "lives_at",
            Self::Runs => "runs",
        }
    }
    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|p| p.as_str() == s)
    }
    /// Human label used by UIs, from the subject's point of view.
    pub fn label(self) -> &'static str {
        match self {
            Self::SoldAt => "Sold at",
            Self::DroppedBy => "Dropped by",
            Self::CraftedFrom => "Ingredient",
            Self::Produces => "Produces",
            Self::GiftLoves => "Loves",
            Self::GiftLikes => "Likes",
            Self::GiftNeutral => "Neutral",
            Self::GiftDislikes => "Dislikes",
            Self::GiftHates => "Hates",
            Self::FoundIn => "Found in",
            Self::LivesAt => "Lives at",
            Self::Runs => "Runs",
        }
    }
    /// Label from the object's point of view (reverse edge).
    pub fn reverse_label(self) -> &'static str {
        match self {
            Self::SoldAt => "Sells",
            Self::DroppedBy => "Drops",
            Self::CraftedFrom => "Used in",
            Self::Produces => "Made by",
            Self::GiftLoves => "Loved by",
            Self::GiftLikes => "Liked by",
            Self::GiftNeutral => "Neutral for",
            Self::GiftDislikes => "Disliked by",
            Self::GiftHates => "Hated by",
            Self::FoundIn => "Has",
            Self::LivesAt => "Home of",
            Self::Runs => "Run by",
        }
    }
}

/// (No `deny_unknown_fields` here: serde does not support it together with
/// `flatten`; unknown keys are rejected by the flattened `Provenance` instead.)
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Relation {
    pub subject: String,
    pub predicate: Predicate,
    pub object: String,
    /// Free-form typed details (price, seasons, quantity...).
    #[serde(default, skip_serializing_if = "is_empty_object")]
    pub data: serde_json::Value,
    #[serde(flatten)]
    pub provenance: Provenance,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Season {
    Spring,
    Summer,
    Fall,
    Winter,
}

impl Season {
    pub const ALL: [Season; 4] = [Self::Spring, Self::Summer, Self::Fall, Self::Winter];
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Spring => "spring",
            Self::Summer => "summer",
            Self::Fall => "fall",
            Self::Winter => "winter",
        }
    }
    pub fn parse(s: &str) -> Option<Self> {
        let s = s.trim().to_ascii_lowercase();
        Self::ALL.into_iter().find(|x| x.as_str() == s)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Weekday {
    Mon,
    Tue,
    Wed,
    Thu,
    Fri,
    Sat,
    Sun,
}

impl Weekday {
    pub const ALL: [Weekday; 7] = [
        Self::Mon,
        Self::Tue,
        Self::Wed,
        Self::Thu,
        Self::Fri,
        Self::Sat,
        Self::Sun,
    ];
    /// Stardew-style calendar: day 1 of every season is a Monday.
    pub fn from_day_of_month(day: u8) -> Weekday {
        Self::ALL[((day.max(1) - 1) % 7) as usize]
    }
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Mon => "mon",
            Self::Tue => "tue",
            Self::Wed => "wed",
            Self::Thu => "thu",
            Self::Fri => "fri",
            Self::Sat => "sat",
            Self::Sun => "sun",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Weather {
    Sun,
    Rain,
    Storm,
    Snow,
    Wind,
}

impl Weather {
    pub const ALL: [Weather; 5] = [Self::Sun, Self::Rain, Self::Storm, Self::Snow, Self::Wind];
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Sun => "sun",
            Self::Rain => "rain",
            Self::Storm => "storm",
            Self::Snow => "snow",
            Self::Wind => "wind",
        }
    }
    pub fn parse(s: &str) -> Option<Self> {
        let s = s.trim().to_ascii_lowercase();
        Self::ALL.into_iter().find(|x| x.as_str() == s)
    }
    /// Stardew treats storms as rain for schedule purposes.
    pub fn is_rainy(self) -> bool {
        matches!(self, Self::Rain | Self::Storm)
    }
}

/// Heart-level requirement (friendship with the player).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HeartCondition {
    /// NPC whose friendship counts; defaults to the schedule's own NPC.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub npc: Option<String>,
    pub min: u8,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct YearCondition {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max: Option<u32>,
}

/// All present conditions must hold (AND). Absent = no constraint.
/// Lists are OR within themselves.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Conditions {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub season: Option<Vec<Season>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub day_of_month: Option<Vec<u8>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub weekday: Option<Vec<Weekday>>,
    /// Matches if the current weather is in the list. `rain` also matches storms.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub weather: Option<Vec<Weather>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub heart_level: Option<HeartCondition>,
    /// Festival id (e.g. `festival:egg_festival`) that must be active today.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub festival: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub year: Option<YearCondition>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScheduleEntry {
    /// 24h clock as HHMM, e.g. 930 = 9:30am, 1800 = 6pm, 2500 = 1am.
    pub time: u16,
    /// Location entity id.
    pub location: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub x: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub y: Option<i32>,
    /// Short human note, e.g. "behind the counter".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

/// (No `deny_unknown_fields` here: serde does not support it together with
/// `flatten`; unknown keys are rejected by the flattened `Provenance` instead.)
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ScheduleRule {
    /// Unique, e.g. `npc:abigail/spring_mon`.
    pub id: String,
    pub npc: String,
    /// Lower value wins when several rules match (mirrors the game's key lookup order).
    pub priority: u32,
    /// Game-style key or human label, e.g. "spring_Mon", "rain", "Egg Festival".
    pub label: String,
    #[serde(default)]
    pub conditions: Conditions,
    /// Sorted by time ascending.
    pub entries: Vec<ScheduleEntry>,
    #[serde(flatten)]
    pub provenance: Provenance,
}

/// (No `deny_unknown_fields` here: serde does not support it together with
/// `flatten`; unknown keys are rejected by the flattened `Provenance` instead.)
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Festival {
    /// e.g. `festival:egg_festival`
    pub id: String,
    pub name: String,
    pub season: Season,
    pub day: u8,
    pub start_time: u16,
    pub end_time: u16,
    /// Location entity id.
    pub location: String,
    #[serde(flatten)]
    pub provenance: Provenance,
}

/// A whole pack as JSON (the pipeline's validated output and the compiler's input).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PackDoc {
    pub schema_version: u32,
    /// Game id, e.g. `stardew_valley`.
    pub game: String,
    pub game_name: String,
    pub pack_version: String,
    /// SPDX id of the data licence, e.g. `CC-BY-NC-SA-3.0`.
    pub data_license: String,
    pub attribution: String,
    /// `unreviewed` until a human runs `oa-pipeline approve`.
    pub review_status: String,
    /// The game's colour in the overlay, `#RRGGBB` (optional).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub accent: Option<String>,
    pub entities: Vec<Entity>,
    #[serde(default)]
    pub relations: Vec<Relation>,
    #[serde(default)]
    pub schedules: Vec<ScheduleRule>,
    #[serde(default)]
    pub festivals: Vec<Festival>,
}

fn is_empty_object(v: &serde_json::Value) -> bool {
    match v {
        serde_json::Value::Null => true,
        serde_json::Value::Object(m) => m.is_empty(),
        _ => false,
    }
}
