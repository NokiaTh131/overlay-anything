//! Pure UI state: everything that is not drawing.
//!
//! Nothing in here touches egui, a window or a GPU, so it is fully unit-tested
//! with a fake [`Backend`].

use crate::backend::Backend;
use oa_core::{
    Entity, EntityKind, RelationView, SearchHit, Season, Weather, WhereIs, WhereIsQuery,
};

/// Maximum number of search hits shown in the list.
pub const SEARCH_LIMIT: usize = 40;

/// Days per season (Stardew calendar).
pub const DAYS_PER_SEASON: u8 = 28;

/// Highest heart level an NPC can reach (spouse).
pub const MAX_HEARTS: u8 = 14;

// ---------------------------------------------------------------------------
// Fold state machine
// ---------------------------------------------------------------------------

/// The window never hides: it is either the full panel (unfolded) or a compact
/// always-on-top bar (folded). The state machine is trivial on purpose: the
/// only interesting part is what each transition must *do* (see [`FoldTransition`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fold {
    Unfolded,
    Folded,
}

/// What the shell must do after a fold event.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FoldTransition {
    /// Nothing changed.
    None,
    /// Grow to the full panel, focus the window and the search box.
    Unfold,
    /// Shrink to the compact bar.
    Fold,
}

impl Fold {
    pub fn from_bool(unfolded: bool) -> Self {
        if unfolded {
            Self::Unfolded
        } else {
            Self::Folded
        }
    }
    pub fn is_unfolded(self) -> bool {
        self == Self::Unfolded
    }
    /// Hotkey press or fold button.
    pub fn toggle(self) -> (Self, FoldTransition) {
        match self {
            Self::Unfolded => (Self::Folded, FoldTransition::Fold),
            Self::Folded => (Self::Unfolded, FoldTransition::Unfold),
        }
    }
    pub fn unfold(self) -> (Self, FoldTransition) {
        match self {
            Self::Unfolded => (self, FoldTransition::None),
            Self::Folded => (Self::Unfolded, FoldTransition::Unfold),
        }
    }
    pub fn fold(self) -> (Self, FoldTransition) {
        match self {
            Self::Folded => (self, FoldTransition::None),
            Self::Unfolded => (Self::Folded, FoldTransition::Fold),
        }
    }
}

// ---------------------------------------------------------------------------
// Keys and actions
// ---------------------------------------------------------------------------

/// Navigation keys the drawing layer forwards to the state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NavKey {
    Up,
    Down,
    Enter,
    Esc,
}

/// Side effect requested by the state that the shell must perform.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    None,
    /// Show the "Choose a game" screen (game name clicked in the bar).
    ChooseGame,
    /// Switch to game `n` of the discovered packs.
    PickGame(usize),
    /// Fold to the compact bar (Esc on the list screen, fold button, local shortcut).
    Fold,
    /// Unfold to the full panel (unfold button, local shortcut while folded).
    Unfold,
}

// ---------------------------------------------------------------------------
// Detail card
// ---------------------------------------------------------------------------

/// One group of relations sharing the same label ("Loves", "Sold at"...).
#[derive(Debug, Clone, PartialEq)]
pub struct RelationGroup {
    pub label: &'static str,
    pub items: Vec<RelationItem>,
}

/// A relation plus its precomputed one-line `data` text (price, seasons...).
#[derive(Debug, Clone, PartialEq)]
pub struct RelationItem {
    pub view: RelationView,
    pub data_text: Option<String>,
}

/// One-line text for a relation's free-form `data` ("Price: 50 · Seasons: spring").
pub fn data_text(data: &serde_json::Value) -> Option<String> {
    let rows = ext_rows(data);
    if rows.is_empty() {
        return None;
    }
    Some(
        rows.into_iter()
            .map(|(k, v)| format!("{k}: {v}"))
            .collect::<Vec<_>>()
            .join(" · "),
    )
}

/// Everything the detail card shows, computed once when it is opened (never per frame).
#[derive(Debug, Clone, PartialEq)]
pub struct Detail {
    pub entity: Entity,
    /// `ext` flattened to display rows, in key order.
    pub ext_rows: Vec<(String, String)>,
    pub relations: Vec<RelationGroup>,
    /// Error while loading relations (the card still shows).
    pub relations_error: Option<String>,
}

impl Detail {
    pub fn is_npc(&self) -> bool {
        self.entity.kind == EntityKind::Npc
    }
}

/// Screens on the navigation stack. The list is implicit at the bottom.
#[derive(Debug, Clone, PartialEq)]
pub enum Screen {
    Detail(Box<Detail>),
}

// ---------------------------------------------------------------------------
// "Where now?" inputs
// ---------------------------------------------------------------------------

/// Raw, editable inputs of the "Where now?" panel (text fields stay as typed).
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct WhereNowInputs {
    pub season: Season,
    pub day: String,
    pub time: String,
    pub weather: Weather,
    pub hearts: String,
}

impl Default for WhereNowInputs {
    fn default() -> Self {
        Self {
            season: Season::Spring,
            day: "1".into(),
            time: "12:00".into(),
            weather: Weather::Sun,
            hearts: String::new(),
        }
    }
}

impl WhereNowInputs {
    /// Validate all fields into a query, or return the first problem as a message.
    pub fn to_query(&self) -> Result<WhereIsQuery, String> {
        let day = parse_day(&self.day)?;
        let time = parse_time(&self.time)?;
        let hearts = parse_hearts(&self.hearts)?;
        Ok(WhereIsQuery {
            season: self.season,
            day,
            time,
            weather: self.weather,
            hearts,
            year: None,
        })
    }
}

/// Result of the last "Where now?" lookup.
#[derive(Debug, Clone, PartialEq)]
pub enum WhereNowResult {
    /// Not computed yet.
    Pending,
    Found(Box<WhereIs>),
    /// No rule matched.
    Unknown,
    /// Input validation or backend error.
    Error(String),
}

/// Day of the season, 1..=28.
pub fn parse_day(s: &str) -> Result<u8, String> {
    let s = s.trim();
    match s.parse::<u8>() {
        Ok(d) if (1..=DAYS_PER_SEASON).contains(&d) => Ok(d),
        _ => Err(format!("Day must be 1-{DAYS_PER_SEASON}")),
    }
}

/// Hearts 0..=14; empty means "not specified" (core assumes 0).
pub fn parse_hearts(s: &str) -> Result<Option<u8>, String> {
    let s = s.trim();
    if s.is_empty() {
        return Ok(None);
    }
    match s.parse::<u8>() {
        Ok(h) if h <= MAX_HEARTS => Ok(Some(h)),
        _ => Err(format!("Hearts must be 0-{MAX_HEARTS}")),
    }
}

/// Parse a user-typed in-game time into Stardew HHMM (600..=2600).
///
/// Accepts `9:30pm`, `9pm`, `9:30 PM`, `21:30`, `2130`, `930`, `21`, `1am`
/// (= 2500), `2:00am` (= 2600), `12am` (= 2400), `25:00`. A bare 24h hour
/// before 6 is read as after midnight (`1:30` = 2530).
pub fn parse_time(s: &str) -> Result<u16, String> {
    const ERR: &str = "Time must be 6:00am-2:00am (e.g. 9:30pm or 2130)";
    let lower = s.trim().to_ascii_lowercase();
    let compact: String = lower
        .chars()
        .filter(|c| !c.is_whitespace() && *c != '.')
        .collect();
    let (body, meridiem) = if let Some(b) = compact
        .strip_suffix("am")
        .or_else(|| compact.strip_suffix('a'))
    {
        (b, Some(false))
    } else if let Some(b) = compact
        .strip_suffix("pm")
        .or_else(|| compact.strip_suffix('p'))
    {
        (b, Some(true))
    } else {
        (compact.as_str(), None)
    };
    if body.is_empty() {
        return Err(ERR.into());
    }
    let (hour, minute): (u16, u16) = if let Some((h, m)) = body.split_once(':') {
        if h.is_empty() || m.len() != 2 {
            return Err(ERR.into());
        }
        (h.parse().map_err(|_| ERR)?, m.parse().map_err(|_| ERR)?)
    } else {
        if !body.bytes().all(|b| b.is_ascii_digit()) || body.len() > 4 {
            return Err(ERR.into());
        }
        let n: u16 = body.parse().map_err(|_| ERR)?;
        if body.len() <= 2 {
            (n, 0)
        } else {
            (n / 100, n % 100)
        }
    };
    if minute > 59 {
        return Err(ERR.into());
    }
    let hour = match meridiem {
        Some(pm) => {
            if !(1..=12).contains(&hour) {
                return Err(ERR.into());
            }
            match (pm, hour) {
                (false, 12) => 24,
                (false, h) if h < 6 => h + 24,
                (false, h) => h,
                (true, 12) => 12,
                (true, h) => h + 12,
            }
        }
        None => match hour {
            0..=5 => hour + 24,
            h => h,
        },
    };
    let t = hour * 100 + minute;
    if (600..=2600).contains(&t) {
        Ok(t)
    } else {
        Err(ERR.into())
    }
}

/// Format HHMM (600..=2600) as a 12h clock string, e.g. 2130 -> "9:30pm", 2500 -> "1:00am".
pub fn format_time(t: u16) -> String {
    let h = (t / 100) % 24;
    let m = t % 100;
    let (h12, suffix) = match h {
        0 => (12, "am"),
        1..=11 => (h, "am"),
        12 => (12, "pm"),
        _ => (h - 12, "pm"),
    };
    format!("{h12}:{m:02}{suffix}")
}

// ---------------------------------------------------------------------------
// Ext JSON -> rows (game-agnostic)
// ---------------------------------------------------------------------------

/// Flatten an arbitrary `ext` JSON object into display rows.
///
/// Nested objects become dotted keys; arrays of scalars are comma-joined;
/// anything else is compact JSON. Keys are humanised (`gift_tastes` -> `Gift tastes`).
pub fn ext_rows(ext: &serde_json::Value) -> Vec<(String, String)> {
    let mut out = Vec::new();
    if let serde_json::Value::Object(map) = ext {
        for (k, v) in map {
            flatten_into(&humanize_key(k), v, &mut out);
        }
    } else if !ext.is_null() {
        out.push(("Value".to_string(), scalar_or_json(ext)));
    }
    out
}

fn flatten_into(key: &str, v: &serde_json::Value, out: &mut Vec<(String, String)>) {
    use serde_json::Value;
    match v {
        Value::Null => {}
        Value::Object(map) if !map.is_empty() => {
            for (k, child) in map {
                flatten_into(&format!("{key} / {}", humanize_key(k)), child, out);
            }
        }
        Value::Array(items) if items.is_empty() => {}
        Value::Array(items) if items.iter().all(is_scalar) => {
            out.push((
                key.to_string(),
                items
                    .iter()
                    .map(scalar_or_json)
                    .collect::<Vec<_>>()
                    .join(", "),
            ));
        }
        // Entity ids (`location:pierres_general_store`) are links, not facts to read.
        Value::String(s) if is_entity_id(s) => {}
        other => out.push((key.to_string(), scalar_or_json(other))),
    }
}

fn is_entity_id(s: &str) -> bool {
    s.split_once(':').is_some_and(|(kind, slug)| {
        matches!(kind, "npc" | "item" | "location" | "recipe" | "festival")
            && !slug.is_empty()
            && slug
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
    })
}

fn is_scalar(v: &serde_json::Value) -> bool {
    matches!(
        v,
        serde_json::Value::String(_) | serde_json::Value::Number(_) | serde_json::Value::Bool(_)
    )
}

fn scalar_or_json(v: &serde_json::Value) -> String {
    match v {
        serde_json::Value::String(s) => s.clone(),
        serde_json::Value::Bool(true) => "yes".into(),
        serde_json::Value::Bool(false) => "no".into(),
        other => other.to_string(),
    }
}

/// `gift_tastes` -> `Gift tastes`, `sellPrice` -> `Sell price`.
/// Fallback game colours (white text reads on each at >= 4.5:1).
pub const ACCENTS: [[u8; 3]; 8] = [
    [0x2e, 0x6b, 0x9e], // blue
    [0x2e, 0x7d, 0x32], // green
    [0x8e, 0x24, 0xaa], // purple
    [0xad, 0x14, 0x57], // magenta
    [0xb2, 0x3a, 0x1e], // rust
    [0x00, 0x69, 0x5c], // teal
    [0x8a, 0x4b, 0x00], // umber
    [0x45, 0x27, 0xa0], // indigo
];

/// A game's colour: the pack's own `#RRGGBB`, else a fixed pick from
/// [`ACCENTS`] by the game id, so each game keeps its colour across launches.
pub fn accent_rgb(game: &str, meta: Option<&str>) -> [u8; 3] {
    let hex = meta
        .and_then(|m| m.strip_prefix('#'))
        .filter(|h| h.len() == 6);
    if let Some(v) = hex.and_then(|h| u32::from_str_radix(h, 16).ok()) {
        return [(v >> 16) as u8, (v >> 8) as u8, v as u8];
    }
    let h = game.bytes().fold(2_166_136_261u32, |h, b| {
        (h ^ b as u32).wrapping_mul(16_777_619)
    });
    ACCENTS[h as usize % ACCENTS.len()]
}

pub fn humanize_key(k: &str) -> String {
    let mut out = String::with_capacity(k.len() + 4);
    let mut prev_lower = false;
    for c in k.chars() {
        if c == '_' || c == '-' {
            out.push(' ');
            prev_lower = false;
        } else if c.is_uppercase() && prev_lower {
            out.push(' ');
            out.extend(c.to_lowercase());
            prev_lower = false;
        } else {
            out.push(c);
            prev_lower = c.is_lowercase() || c.is_ascii_digit();
        }
    }
    let mut chars = out.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => out,
    }
}

/// Group relations by their label, keeping first-seen order of labels.
pub fn group_relations(rels: Vec<RelationView>) -> Vec<RelationGroup> {
    let mut groups: Vec<RelationGroup> = Vec::new();
    for view in rels {
        let label = view.label();
        let item = RelationItem {
            data_text: data_text(&view.data),
            view,
        };
        match groups.iter_mut().find(|g| g.label == label) {
            Some(g) => g.items.push(item),
            None => groups.push(RelationGroup {
                label,
                items: vec![item],
            }),
        }
    }
    groups
}

/// Clamp a selection index to a list of `len` items (0 when empty).
pub fn clamp_selection(sel: usize, len: usize) -> usize {
    if len == 0 {
        0
    } else {
        sel.min(len - 1)
    }
}

// ---------------------------------------------------------------------------
// The app state
// ---------------------------------------------------------------------------

/// All non-drawing state of the overlay.
#[derive(Debug)]
pub struct AppState {
    /// Search box text (bound to the TextEdit).
    pub query: String,
    /// The trimmed query the current `results` belong to.
    last_query: String,
    pub results: Vec<SearchHit>,
    pub selected: usize,
    /// Navigation stack above the list (empty = list screen).
    pub stack: Vec<Screen>,
    pub error: Option<String>,
    pub where_now: WhereNowInputs,
    pub where_result: WhereNowResult,
    /// The inputs `where_result` was computed for (None = never).
    where_for: Option<(String, WhereNowInputs)>,
    /// Game name from pack meta (shown in the bar).
    pub pack_label: Option<String>,
    /// The loaded game's colour (RGB).
    pub accent: [u8; 3],
    /// The pack has NPC schedules, so NPC cards get the "Where now?" panel.
    pub has_schedules: bool,
    /// The pack has pictures: result rows leave room for them.
    pub has_images: bool,
    /// The "Choose a game" screen is showing.
    pub picking: bool,
    /// Highlighted row on the "Choose a game" screen.
    pub game_sel: usize,
    pub fold: Fold,
    /// The search box should take keyboard focus on the next frame.
    pub focus_search: bool,
    /// The selected row should be scrolled into view on the next frame.
    pub scroll_to_selected: bool,
    /// Number of searches run (for tests and `--measure`).
    pub searches_run: u32,
}

impl AppState {
    pub fn new(unfolded: bool) -> Self {
        Self {
            query: String::new(),
            last_query: String::new(),
            results: Vec::new(),
            selected: 0,
            stack: Vec::new(),
            error: None,
            where_now: WhereNowInputs::default(),
            where_result: WhereNowResult::Pending,
            where_for: None,
            pack_label: None,
            accent: ACCENTS[0],
            has_schedules: false,
            has_images: false,
            picking: false,
            game_sel: 0,
            fold: Fold::from_bool(unfolded),
            focus_search: unfolded,
            scroll_to_selected: false,
            searches_run: 0,
        }
    }

    /// Read pack metadata once at startup.
    pub fn load_meta(&mut self, backend: &dyn Backend) {
        self.pack_label = backend.meta("game_name").ok().flatten();
        let game = backend.meta("game").ok().flatten();
        let id = game.as_deref().or(self.pack_label.as_deref()).unwrap_or("");
        self.accent = accent_rgb(id, backend.meta("accent").ok().flatten().as_deref());
        let positive =
            |key| matches!(backend.meta(key), Ok(Some(n)) if n.parse().is_ok_and(|n: u64| n > 0));
        self.has_schedules = positive("schedule_rule_count");
        self.has_images = positive("image_count");
    }

    pub fn in_detail(&self) -> bool {
        !self.stack.is_empty()
    }

    pub fn current_detail(&self) -> Option<&Detail> {
        match self.stack.last() {
            Some(Screen::Detail(d)) => Some(d),
            None => None,
        }
    }

    /// Entity ids of the open cards, bottom first.
    pub fn open_cards(&self) -> Vec<String> {
        self.stack
            .iter()
            .map(|Screen::Detail(d)| d.entity.id.clone())
            .collect()
    }

    /// Bring back a folded session: same search, selection, cards and "Where
    /// now?" inputs. Cards the pack no longer has are skipped.
    pub fn resume(
        &mut self,
        query: String,
        selected: usize,
        cards: &[String],
        where_now: WhereNowInputs,
        backend: &dyn Backend,
    ) {
        self.query = query;
        self.sync_query(backend);
        self.selected = clamp_selection(selected, self.results.len());
        self.where_now = where_now;
        for id in cards {
            self.open(id, backend);
        }
        self.error = None;
        self.focus_search = !self.in_detail();
    }

    /// Call after the search box may have changed. Searches only when the
    /// trimmed text differs from the last searched text. Returns whether a search ran.
    pub fn sync_query(&mut self, backend: &dyn Backend) -> bool {
        let q = self.query.trim();
        if q == self.last_query {
            return false;
        }
        self.last_query = q.to_string();
        self.selected = 0;
        self.scroll_to_selected = true;
        if q.is_empty() {
            self.results.clear();
            self.error = None;
            return false;
        }
        self.searches_run += 1;
        match backend.search(q, SEARCH_LIMIT) {
            Ok(hits) => {
                self.results = hits;
                self.error = None;
            }
            Err(e) => {
                self.results.clear();
                self.error = Some(format!("Search failed: {e}"));
            }
        }
        true
    }

    /// Handle a navigation key. Returns the side effect the shell must perform.
    pub fn handle_key(&mut self, key: NavKey, backend: &dyn Backend) -> Action {
        match key {
            NavKey::Esc => {
                if self.stack.pop().is_some() {
                    if self.stack.is_empty() {
                        self.focus_search = true;
                        self.scroll_to_selected = true;
                    }
                    Action::None
                } else {
                    Action::Fold
                }
            }
            _ if self.in_detail() => Action::None,
            NavKey::Up => {
                self.move_selection(-1);
                Action::None
            }
            NavKey::Down => {
                self.move_selection(1);
                Action::None
            }
            NavKey::Enter => {
                if let Some(hit) = self.results.get(self.selected) {
                    let id = hit.id.clone();
                    self.open(&id, backend);
                }
                Action::None
            }
        }
    }

    pub fn move_selection(&mut self, delta: isize) {
        if self.results.is_empty() {
            self.selected = 0;
            return;
        }
        let len = self.results.len() as isize;
        let next = (self.selected as isize + delta).clamp(0, len - 1);
        self.selected = clamp_selection(next as usize, self.results.len());
        self.scroll_to_selected = true;
    }

    /// Click on a result row.
    pub fn click_result(&mut self, index: usize, backend: &dyn Backend) {
        if index < self.results.len() {
            self.selected = index;
            let id = self.results[index].id.clone();
            self.open(&id, backend);
        }
    }

    /// Open the detail card for an entity id (pushes onto the stack).
    pub fn open(&mut self, id: &str, backend: &dyn Backend) {
        match backend.get(id) {
            Ok(Some(entity)) => {
                let (relations, relations_error) = match backend.relations(id) {
                    Ok(r) => (group_relations(r), None),
                    Err(e) => (Vec::new(), Some(format!("Relations failed: {e}"))),
                };
                let ext_rows = ext_rows(&entity.ext);
                self.stack.push(Screen::Detail(Box::new(Detail {
                    entity,
                    ext_rows,
                    relations,
                    relations_error,
                })));
                self.error = None;
                self.where_result = WhereNowResult::Pending;
                self.where_for = None;
                if self.current_detail().is_some_and(Detail::is_npc) {
                    self.refresh_where_now(backend);
                }
            }
            Ok(None) => self.error = Some(format!("Not found: {id}")),
            Err(e) => self.error = Some(format!("Could not load {id}: {e}")),
        }
    }

    /// Go back one screen (button in the detail card).
    pub fn back(&mut self) {
        if self.stack.pop().is_some() && self.stack.is_empty() {
            self.focus_search = true;
            self.scroll_to_selected = true;
        }
    }

    /// Recompute "Where now?" for the NPC on top of the stack, but only if the
    /// inputs changed since the last lookup. Returns whether a lookup ran.
    pub fn refresh_where_now(&mut self, backend: &dyn Backend) -> bool {
        let Some(npc) = self
            .current_detail()
            .filter(|d| d.is_npc())
            .map(|d| d.entity.id.clone())
        else {
            return false;
        };
        if self
            .where_for
            .as_ref()
            .is_some_and(|(id, inputs)| *id == npc && *inputs == self.where_now)
        {
            return false;
        }
        self.where_for = Some((npc.clone(), self.where_now.clone()));
        self.where_result = match self.where_now.to_query() {
            Err(msg) => WhereNowResult::Error(msg),
            Ok(q) => match backend.where_is(&npc, &q) {
                Ok(Some(w)) => WhereNowResult::Found(Box::new(w)),
                Ok(None) => WhereNowResult::Unknown,
                Err(e) => WhereNowResult::Error(format!("Lookup failed: {e}")),
            },
        };
        true
    }

    /// Apply a fold transition to the UI state (focus handling).
    pub fn set_fold(&mut self, v: Fold) -> FoldTransition {
        let (next, tr) = match v {
            Fold::Unfolded => self.fold.unfold(),
            Fold::Folded => self.fold.fold(),
        };
        self.fold = next;
        if tr == FoldTransition::Unfold {
            self.focus_search = !self.in_detail();
        }
        tr
    }
}

/// Short badge text for a kind.
pub fn kind_badge(kind: EntityKind) -> &'static str {
    match kind {
        EntityKind::Npc => "NPC",
        EntityKind::Item => "ITEM",
        EntityKind::Location => "PLACE",
        EntityKind::Recipe => "RECIPE",
        EntityKind::Quest => "QUEST",
    }
}

/// Top-left window position that puts a window of `win` size in the top-right
/// corner of a monitor of `monitor` size, `margin` points from the edges.
pub fn top_right_position(monitor: [f32; 2], win: [f32; 2], margin: f32) -> [f32; 2] {
    [
        (monitor[0] - win[0] - margin).max(0.0),
        margin.min((monitor[1] - win[1]).max(0.0)),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::fake::FakeBackend;

    #[test]
    fn resume_restores_a_folded_session() {
        let b = FakeBackend::sample();
        let mut a = AppState::new(true);
        a.query = "a".into();
        a.sync_query(&b);
        a.move_selection(1);
        a.where_now.time = "9pm".into();
        a.open("npc:abigail", &b);
        a.open("item:amethyst", &b);
        a.back();
        a.refresh_where_now(&b); // the card does this on every frame

        let mut r = AppState::new(true);
        let mut cards = a.open_cards();
        assert_eq!(cards, ["npc:abigail"]);
        cards.push("item:gone".into());
        r.resume(a.query.clone(), a.selected, &cards, a.where_now.clone(), &b);
        assert_eq!(r.results, a.results);
        assert_eq!(r.selected, 1);
        assert_eq!(r.stack, a.stack);
        assert_eq!(r.where_result, a.where_result);
        assert!(!r.focus_search && r.error.is_none());
        assert_eq!(r.handle_key(NavKey::Esc, &b), Action::None);
        assert!(!r.in_detail(), "Esc goes back to the same list");
    }

    #[test]
    fn time_parsing() {
        assert_eq!(parse_time("9:30pm"), Ok(2130));
        assert_eq!(parse_time("9:30 PM"), Ok(2130));
        assert_eq!(parse_time("9pm"), Ok(2100));
        assert_eq!(parse_time("9p"), Ok(2100));
        assert_eq!(parse_time("12:00"), Ok(1200));
        assert_eq!(parse_time("12pm"), Ok(1200));
        assert_eq!(parse_time("12am"), Ok(2400));
        assert_eq!(parse_time("1am"), Ok(2500));
        assert_eq!(parse_time("2:00am"), Ok(2600));
        assert_eq!(parse_time("6am"), Ok(600));
        assert_eq!(parse_time("6"), Ok(600));
        assert_eq!(parse_time("21:30"), Ok(2130));
        assert_eq!(parse_time("2130"), Ok(2130));
        assert_eq!(parse_time("930"), Ok(930));
        assert_eq!(parse_time("0930"), Ok(930));
        assert_eq!(parse_time("1:30"), Ok(2530));
        assert_eq!(parse_time("0:10"), Ok(2410));
        assert_eq!(parse_time("25:00"), Ok(2500));
        assert_eq!(parse_time("2600"), Ok(2600));
        assert_eq!(parse_time("  11:10am "), Ok(1110));
        for bad in [
            "", "pm", "3am", "2:10am", "26:10", "9:7", "9:75", "13pm", "0am", "abc", "12345",
            "9:30xm", ":30",
        ] {
            assert!(parse_time(bad).is_err(), "{bad:?} should be rejected");
        }
    }

    #[test]
    fn time_formatting_round_trips() {
        assert_eq!(format_time(2130), "9:30pm");
        assert_eq!(format_time(600), "6:00am");
        assert_eq!(format_time(1200), "12:00pm");
        assert_eq!(format_time(2400), "12:00am");
        assert_eq!(format_time(2500), "1:00am");
        for t in [600u16, 610, 1150, 1200, 1300, 2350, 2400, 2550, 2600] {
            assert_eq!(parse_time(&format_time(t)), Ok(t), "{t}");
        }
    }

    #[test]
    fn day_and_hearts_bounds() {
        assert_eq!(parse_day("1"), Ok(1));
        assert_eq!(parse_day(" 28 "), Ok(28));
        assert!(parse_day("0").is_err());
        assert!(parse_day("29").is_err());
        assert!(parse_day("x").is_err());
        assert_eq!(parse_hearts(""), Ok(None));
        assert_eq!(parse_hearts("10"), Ok(Some(10)));
        assert_eq!(parse_hearts("14"), Ok(Some(14)));
        assert!(parse_hearts("15").is_err());
        assert!(parse_hearts("-1").is_err());
    }

    #[test]
    fn where_inputs_default_and_validation() {
        let mut w = WhereNowInputs::default();
        let q = w.to_query().unwrap();
        assert_eq!(
            (q.season, q.day, q.time, q.weather, q.hearts),
            (Season::Spring, 1, 1200, Weather::Sun, None)
        );
        w.day = "30".into();
        assert!(w.to_query().unwrap_err().contains("Day"));
        w.day = "3".into();
        w.time = "4am".into();
        assert!(w.to_query().unwrap_err().contains("Time"));
    }

    #[test]
    fn fold_machine() {
        let v = Fold::Unfolded;
        assert_eq!(v.toggle(), (Fold::Folded, FoldTransition::Fold));
        assert_eq!(
            Fold::Folded.toggle(),
            (Fold::Unfolded, FoldTransition::Unfold)
        );
        assert_eq!(v.unfold(), (Fold::Unfolded, FoldTransition::None));
        assert_eq!(Fold::Folded.fold(), (Fold::Folded, FoldTransition::None));
        let mut s = AppState::new(false);
        assert!(!s.focus_search);
        assert_eq!(s.set_fold(Fold::Unfolded), FoldTransition::Unfold);
        assert!(s.focus_search);
        assert_eq!(s.set_fold(Fold::Unfolded), FoldTransition::None);
        assert_eq!(s.set_fold(Fold::Folded), FoldTransition::Fold);
    }

    #[test]
    fn search_only_when_text_changes() {
        let b = FakeBackend::sample();
        let mut s = AppState::new(true);
        assert!(!s.sync_query(&b), "empty query never searches");
        s.query = "ab".into();
        assert!(s.sync_query(&b));
        assert!(!s.sync_query(&b), "same text: no new search");
        s.query = " ab ".into();
        assert!(!s.sync_query(&b), "whitespace-only change: no new search");
        assert_eq!(b.search_calls(), 1);
        s.query = "abi".into();
        assert!(s.sync_query(&b));
        assert_eq!(b.search_calls(), 2);
        assert_eq!(s.searches_run, 2);
        s.query.clear();
        assert!(!s.sync_query(&b));
        assert!(s.results.is_empty());
        assert_eq!(b.search_calls(), 2);
    }

    #[test]
    fn selection_clamps_and_resets() {
        let b = FakeBackend::sample();
        let mut s = AppState::new(true);
        s.query = "a".into();
        s.sync_query(&b);
        let n = s.results.len();
        assert!(n >= 3);
        s.handle_key(NavKey::Up, &b);
        assert_eq!(s.selected, 0);
        for _ in 0..10 {
            s.handle_key(NavKey::Down, &b);
        }
        assert_eq!(s.selected, n - 1);
        s.query = "ab".into();
        s.sync_query(&b);
        assert_eq!(s.selected, 0, "new search resets selection");
        assert_eq!(clamp_selection(5, 0), 0);
        assert_eq!(clamp_selection(5, 3), 2);
        assert_eq!(clamp_selection(1, 3), 1);
    }

    #[test]
    fn navigation_stack_list_detail() {
        let b = FakeBackend::sample();
        let mut s = AppState::new(true);
        s.query = "abigail".into();
        s.sync_query(&b);
        assert_eq!(s.handle_key(NavKey::Enter, &b), Action::None);
        let d = s.current_detail().expect("detail open");
        assert_eq!(d.entity.id, "npc:abigail");
        assert_eq!(
            d.relations.iter().map(|g| g.label).collect::<Vec<_>>(),
            vec!["Loves", "Lives at"]
        );
        assert_eq!(d.relations[0].items.len(), 2);
        // NPC detail computes where-now immediately with the defaults.
        assert!(
            matches!(&s.where_result, WhereNowResult::Found(w) if w.location_name == "Pierre's General Store")
        );
        // Up/Down/Enter are ignored in the detail screen.
        assert_eq!(s.handle_key(NavKey::Down, &b), Action::None);
        // Navigate to a related entity, then back twice.
        s.open("item:amethyst", &b);
        assert_eq!(s.stack.len(), 2);
        assert!(!s.current_detail().unwrap().is_npc());
        s.focus_search = false;
        assert_eq!(s.handle_key(NavKey::Esc, &b), Action::None);
        assert_eq!(s.stack.len(), 1);
        assert!(!s.focus_search, "still in a detail screen");
        assert_eq!(s.handle_key(NavKey::Esc, &b), Action::None);
        assert!(!s.in_detail());
        assert!(s.focus_search);
        assert_eq!(
            s.handle_key(NavKey::Esc, &b),
            Action::Fold,
            "Esc on the list folds"
        );
    }

    #[test]
    fn open_missing_entity_sets_error() {
        let b = FakeBackend::sample();
        let mut s = AppState::new(true);
        s.open("npc:nobody", &b);
        assert!(!s.in_detail());
        assert!(s.error.as_deref().unwrap().contains("Not found"));
        s.click_result(99, &b); // out of range: no-op
        assert!(!s.in_detail());
    }

    #[test]
    fn where_now_recomputes_only_on_change() {
        let b = FakeBackend::sample();
        let mut s = AppState::new(true);
        s.open("npc:abigail", &b);
        assert_eq!(b.where_calls(), 1);
        assert!(!s.refresh_where_now(&b));
        assert_eq!(b.where_calls(), 1);
        s.where_now.time = "9pm".into();
        assert!(s.refresh_where_now(&b));
        assert_eq!(b.where_calls(), 2);
        assert!(
            matches!(&s.where_result, WhereNowResult::Found(w) if w.location_name == "Abigail's Room")
        );
        s.where_now.day = "99".into();
        assert!(s.refresh_where_now(&b));
        assert_eq!(
            b.where_calls(),
            2,
            "invalid input never reaches the backend"
        );
        assert!(matches!(&s.where_result, WhereNowResult::Error(m) if m.contains("Day")));
        s.where_now.day = "2".into();
        s.where_now.weather = Weather::Snow;
        s.refresh_where_now(&b);
        assert_eq!(s.where_result, WhereNowResult::Unknown);
        // Not an NPC: no lookup.
        s.open("item:amethyst", &b);
        assert!(!s.refresh_where_now(&b));
    }

    #[test]
    fn meta_is_loaded() {
        let b = FakeBackend::sample();
        let mut s = AppState::new(true);
        s.load_meta(&b);
        assert_eq!(s.pack_label.as_deref(), Some("Stardew Valley"));
        assert!(s.has_schedules);
        assert!(s.has_images);
        assert_eq!(s.accent, accent_rgb("stardew_valley", None));
        assert_eq!(accent_rgb("x", Some("#3D7A2A")), [0x3d, 0x7a, 0x2a]);
        assert_eq!(accent_rgb("x", Some("green")), accent_rgb("x", None));
        assert_ne!(
            accent_rgb("stardew_valley", None),
            accent_rgb("village_in_the_shade", None)
        );
    }

    #[test]
    fn ext_flattening_is_generic() {
        let ext = serde_json::json!({
            "birthday": {"season": "fall", "day": 13},
            "sell_price": 50,
            "seasons": ["spring", "summer"],
            "edible": true,
            "nothing": null,
            "empty": [],
            "stages": [{"days": 1}, {"days": 2}],
            "giftTastes": "many",
            "home": "location:pierres_general_store",
            "address": "Pierre's General Store"
        });
        let rows = ext_rows(&ext);
        let get = |k: &str| {
            rows.iter()
                .find(|(key, _)| key == k)
                .map(|(_, v)| v.as_str())
        };
        assert_eq!(get("Birthday / Season"), Some("fall"));
        assert_eq!(get("Birthday / Day"), Some("13"));
        assert_eq!(get("Home"), None);
        assert_eq!(get("Address"), Some("Pierre's General Store"));
        assert_eq!(get("Sell price"), Some("50"));
        assert_eq!(get("Seasons"), Some("spring, summer"));
        assert_eq!(get("Edible"), Some("yes"));
        assert_eq!(get("Stages"), Some(r#"[{"days":1},{"days":2}]"#));
        assert_eq!(get("Gift tastes"), Some("many"));
        assert_eq!(get("Nothing"), None);
        assert_eq!(get("Empty"), None);
        assert!(ext_rows(&serde_json::Value::Null).is_empty());
        assert_eq!(
            ext_rows(&serde_json::json!(3)),
            vec![("Value".to_string(), "3".to_string())]
        );
    }

    #[test]
    fn relation_data_text() {
        assert_eq!(data_text(&serde_json::Value::Null), None);
        assert_eq!(
            data_text(&serde_json::json!({"price": 50, "seasons": ["spring"]})).as_deref(),
            Some("Price: 50 · Seasons: spring")
        );
    }

    #[test]
    fn positioning_top_right() {
        assert_eq!(
            top_right_position([1920.0, 1080.0], [520.0, 640.0], 16.0),
            [1384.0, 16.0]
        );
        assert_eq!(
            top_right_position([400.0, 300.0], [520.0, 640.0], 16.0),
            [0.0, 0.0]
        );
    }

    #[test]
    fn badges_cover_all_kinds() {
        for k in EntityKind::ALL {
            assert!(!kind_badge(k).is_empty());
        }
    }
}
