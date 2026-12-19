//! Drawing only. All decisions live in `state.rs`; this file maps state to
//! widgets and widget events back to state calls.
//!
//! Look: a village notice board. A cork-brown bar (the whole window when
//! folded) heads a cream index card; rows sit on the card's blue ruled lines,
//! the selected row gets a red pushpin, and a red rule underlines card titles.

use crate::backend::Backend;
use crate::state::{self, Action, AppState, Detail, NavKey, WhereNowResult};
use eframe::egui::{
    self,
    text::{LayoutJob, TextFormat, TextWrapping},
    Align, Color32, CornerRadius, FontFamily, FontId, Key, Layout, Margin, Modifiers, Rect,
    Response, RichText, Sense, Stroke, UiBuilder, Vec2,
};
use oa_core::{EntityKind, Season, Weather};

// Palette. Contrast on PAPER: INK 14:1, INK_SOFT 6.3:1, LINK 6.4:1, kind and
// season inks all >= 4.5:1; ON_CORK 8:1 and ON_CORK_SOFT 5:1 on CORK.
pub const CORK: Color32 = Color32::from_rgb(0x6e, 0x4a, 0x2c);
const CORK_HOVER: Color32 = Color32::from_rgb(0x85, 0x5c, 0x39);
const ON_CORK: Color32 = Color32::from_rgb(0xfb, 0xf3, 0xe2);
const ON_CORK_SOFT: Color32 = Color32::from_rgb(0xe0, 0xcc, 0xae);
pub const PAPER: Color32 = Color32::from_rgb(0xfb, 0xf6, 0xea);
pub const PAPER_DEEP: Color32 = Color32::from_rgb(0xf2, 0xe9, 0xd3);
pub const HOVER: Color32 = Color32::from_rgb(0xf0, 0xe6, 0xd0);
pub const INK: Color32 = Color32::from_rgb(0x2a, 0x21, 0x18);
pub const INK_SOFT: Color32 = Color32::from_rgb(0x6a, 0x5a, 0x49);
pub const RULE: Color32 = Color32::from_rgb(0xc9, 0xd8, 0xe6);
pub const RULE_STRONG: Color32 = Color32::from_rgb(0xb5, 0xa4, 0x8a);
const RED_RULE: Color32 = Color32::from_rgb(0xcc, 0x4b, 0x37);
const PIN_TINT: Color32 = Color32::from_rgb(0xf6, 0xe0, 0xd0);
pub const LINK: Color32 = Color32::from_rgb(0x2c, 0x5a, 0x88);
const WARN_INK: Color32 = Color32::from_rgb(0x85, 0x4f, 0x00);
const WARN_TINT: Color32 = Color32::from_rgb(0xfb, 0xeb, 0xc8);

// Type scale (Atkinson Hyperlegible, ~1.15 steps).
const META: f32 = 12.5;
const BODY: f32 = 14.5;
const ROW: f32 = 16.0;
const INPUT: f32 = 17.0;
const PLACE: f32 = 19.0;
const TITLE: f32 = 22.0;

const PAD: i8 = 14;
const RADIUS: u8 = 10;

/// Font family name of the bold face (registered in `app::configure_context`).
pub const BOLD: &str = "bold";

fn bold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(BOLD.into()))
}

fn text(s: impl Into<String>, size: f32, color: Color32) -> RichText {
    RichText::new(s).size(size).color(color)
}

fn strong(s: impl Into<String>, size: f32, color: Color32) -> RichText {
    RichText::new(s).font(bold(size)).color(color)
}

/// Small spaced capitals for section labels ("WHERE NOW?", "LOVES  9").
fn caps(s: &str, color: Color32) -> LayoutJob {
    let mut job = LayoutJob::default();
    job.append(
        &s.to_uppercase(),
        0.0,
        TextFormat {
            font_id: bold(11.0),
            color,
            extra_letter_spacing: 0.9,
            ..Default::default()
        },
    );
    job
}

/// Mix `c` into PAPER (`t` = share of `c`), for tinted chips.
fn on_paper(c: Color32, t: f32) -> Color32 {
    let m = |a: u8, b: u8| (a as f32 + (b as f32 - a as f32) * t).round() as u8;
    Color32::from_rgb(
        m(PAPER.r(), c.r()),
        m(PAPER.g(), c.g()),
        m(PAPER.b(), c.b()),
    )
}

fn kind_color(kind: EntityKind) -> Color32 {
    match kind {
        EntityKind::Npc => Color32::from_rgb(0xa3, 0x3d, 0x63),
        EntityKind::Item => Color32::from_rgb(0x3a, 0x6e, 0x2f),
        EntityKind::Location => Color32::from_rgb(0x2c, 0x5a, 0x88),
        EntityKind::Recipe => Color32::from_rgb(0x86, 0x50, 0x18),
        EntityKind::Quest => Color32::from_rgb(0x67, 0x47, 0x96),
    }
}

fn season_color(s: Season) -> Color32 {
    match s {
        Season::Spring => Color32::from_rgb(0x3f, 0x7d, 0x2e),
        Season::Summer => Color32::from_rgb(0x8f, 0x62, 0x00),
        Season::Fall => Color32::from_rgb(0xb0, 0x4a, 0x1f),
        Season::Winter => Color32::from_rgb(0x2f, 0x67, 0x9c),
    }
}

fn capitalize(s: &str) -> String {
    let mut c = s.chars();
    c.next()
        .map(|f| f.to_uppercase().chain(c).collect())
        .unwrap_or_default()
}

/// Keys handled by the state machine are consumed before any widget sees them,
/// so the search box keeps focus on Enter/Esc and Up/Down don't move its cursor.
fn take_nav_keys(ui: &egui::Ui) -> Vec<NavKey> {
    ui.input_mut(|i| {
        let mut keys = Vec::new();
        for (k, nav) in [
            (Key::ArrowUp, NavKey::Up),
            (Key::ArrowDown, NavKey::Down),
            (Key::Enter, NavKey::Enter),
            (Key::Escape, NavKey::Esc),
        ] {
            while i.consume_key(Modifiers::NONE, k) {
                keys.push(nav);
            }
        }
        keys
    })
}

/// Local fallback for the toggle shortcut when the window has focus (e.g. the
/// global registration failed or the platform does not support it).
fn take_local_toggle(ui: &egui::Ui) -> bool {
    ui.input_mut(|i| i.consume_key(Modifiers::CTRL | Modifiers::SHIFT, Key::Space))
}

fn toggle_action(unfolded: bool) -> Action {
    if unfolded {
        Action::Fold
    } else {
        Action::Unfold
    }
}

/// Draw one frame. Returns the side effect the shell must perform.
pub fn draw(
    ui: &mut egui::Ui,
    st: &mut AppState,
    backend: Option<&dyn Backend>,
    missing: Option<&str>,
    games: &[String],
) -> Action {
    let unfolded = st.fold.is_unfolded();
    let mut action = Action::None;
    if take_local_toggle(ui) {
        action = toggle_action(unfolded);
    }
    let keys = take_nav_keys(ui);
    let full = ui.max_rect();

    if !unfolded {
        // Folded: the bar is the whole window. Keys typed into it do nothing.
        if bar(ui, full, st, false, false) != Action::None {
            action = Action::Unfold;
        }
        return action;
    }

    ui.painter()
        .rect_filled(full, CornerRadius::same(RADIUS), PAPER);
    ui.painter().rect_stroke(
        full,
        CornerRadius::same(RADIUS),
        Stroke::new(1.0, RULE_STRONG),
        egui::StrokeKind::Inside,
    );
    let bar_rect = Rect::from_min_size(full.min, Vec2::new(full.width(), crate::app::BAR_HEIGHT));
    match bar(ui, bar_rect, st, true, games.len() > 1) {
        Action::None => {}
        a => action = a,
    }
    let body = Rect::from_min_max(egui::pos2(full.min.x, bar_rect.max.y), full.max);
    ui.scope_builder(UiBuilder::new().max_rect(body), |ui| {
        egui::Frame::new()
            .inner_margin(Margin {
                left: PAD,
                right: PAD,
                top: 12,
                bottom: 10,
            })
            .show(ui, |ui| {
                ui.set_min_size(ui.available_size());
                if st.picking {
                    match game_picker(ui, st, games, &keys, backend.is_some()) {
                        Action::None => {}
                        a => action = a,
                    }
                    return;
                }
                let Some(backend) = backend else {
                    if keys.contains(&NavKey::Esc) {
                        action = Action::Fold;
                    }
                    missing_pack(ui, missing.unwrap_or("?"));
                    return;
                };
                for k in keys {
                    if st.handle_key(k, backend) == Action::Fold {
                        action = Action::Fold;
                    }
                }
                if st.in_detail() {
                    detail(ui, st, backend);
                } else {
                    list(ui, st, backend);
                }
            });
    });
    action
}

/// The cork bar: drag handle, name, game switch, context and the fold toggle.
/// Returns `Fold`/`Unfold` for the toggle (button, or a click on the folded
/// bar) and `ChooseGame` when the game name is clicked.
fn bar(ui: &mut egui::Ui, rect: Rect, st: &AppState, unfolded: bool, switchable: bool) -> Action {
    let radius = if unfolded {
        CornerRadius {
            nw: RADIUS,
            ne: RADIUS,
            sw: 0,
            se: 0,
        }
    } else {
        CornerRadius::same(RADIUS)
    };
    // The window has no decorations: the bar doubles as a drag handle.
    let handle = ui.interact(rect, ui.scope_id().with("bar"), Sense::click_and_drag());
    if handle.drag_started() {
        ui.ctx().send_viewport_cmd(egui::ViewportCommand::StartDrag);
    }
    let fill = if !unfolded && handle.hovered() {
        CORK_HOVER
    } else {
        CORK
    };
    ui.painter().rect_filled(rect, radius, fill);

    let mut toggle = !unfolded && handle.clicked();
    let mut choose = false;
    let inner = rect.shrink2(Vec2::new(PAD as f32 - 2.0, 0.0));
    ui.scope_builder(
        UiBuilder::new()
            .max_rect(inner)
            .layout(Layout::left_to_right(Align::Center)),
        |ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            ui.add(egui::Label::new(strong("overlay-anything", 14.0, ON_CORK)).selectable(false));
            // Folded on a card: name what unfolding returns to.
            let context = match st.current_detail() {
                Some(d) if !unfolded => Some(d.entity.name.as_str()),
                _ => st.pack_label.as_deref(),
            };
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if chevron_button(ui, Icon::Close, None, ON_CORK, CORK_HOVER)
                    .on_hover_text("Close overlay-anything")
                    .clicked()
                {
                    ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
                }
                let tip = if unfolded {
                    "Fold to a bar (Ctrl+Shift+Space)"
                } else {
                    "Unfold (Ctrl+Shift+Space)"
                };
                let dir = if unfolded { Icon::Up } else { Icon::Down };
                if chevron_button(ui, dir, None, ON_CORK, CORK_HOVER)
                    .on_hover_text(tip)
                    .clicked()
                {
                    toggle = true;
                }
                ui.add(
                    egui::Label::new(text("Ctrl+Shift+Space", META, ON_CORK_SOFT))
                        .selectable(false),
                );
                if unfolded && switchable {
                    let label = context.unwrap_or("Choose a game");
                    ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                        if chevron_button(ui, Icon::Down, Some(label), ON_CORK_SOFT, CORK_HOVER)
                            .on_hover_text("Switch game")
                            .clicked()
                        {
                            choose = true;
                        }
                    });
                } else if let Some(c) = context {
                    let w = ui.available_width();
                    let job = truncated(c, FontId::proportional(META), ON_CORK_SOFT, w);
                    ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                        ui.add(egui::Label::new(job).selectable(false));
                    });
                }
            });
        },
    );
    if toggle {
        toggle_action(unfolded)
    } else if choose {
        Action::ChooseGame
    } else {
        Action::None
    }
}

/// Selected/hover tint, pushpin and ruled line of a list row.
fn row_background(p: &egui::Painter, rect: Rect, selected: bool, hovered: bool) {
    if selected || hovered {
        p.rect_filled(
            rect.shrink2(Vec2::new(0.0, 1.0)),
            CornerRadius::same(6),
            if selected { PIN_TINT } else { HOVER },
        );
    }
    if selected {
        p.circle_filled(
            egui::pos2(rect.min.x + 10.0, rect.center().y),
            4.0,
            RED_RULE,
        );
    }
    p.hline(
        rect.x_range(),
        p.round_to_pixel_center(rect.max.y - 1.0),
        Stroke::new(1.0, RULE),
    );
}

/// "Choose a game": shown at startup with several packs, or from the bar.
fn game_picker(
    ui: &mut egui::Ui,
    st: &mut AppState,
    games: &[String],
    keys: &[NavKey],
    can_cancel: bool,
) -> Action {
    let mut action = Action::None;
    for k in keys {
        match k {
            NavKey::Up => st.game_sel = st.game_sel.saturating_sub(1),
            NavKey::Down => st.game_sel = (st.game_sel + 1).min(games.len().saturating_sub(1)),
            NavKey::Enter if !games.is_empty() => action = Action::PickGame(st.game_sel),
            NavKey::Esc if can_cancel => {
                st.picking = false;
                st.focus_search = true;
            }
            NavKey::Esc => action = Action::Fold,
            NavKey::Enter => {}
        }
    }
    ui.add_space(4.0);
    ui.label(strong("Choose a game", TITLE, INK));
    red_rule(ui);
    ui.add_space(4.0);
    let width = ui.available_width();
    ui.spacing_mut().item_spacing.y = 0.0;
    for (i, name) in games.iter().enumerate() {
        let (rect, row) = ui.allocate_exact_size(Vec2::new(width, 44.0), Sense::click());
        let p = ui.painter();
        row_background(p, rect, i == st.game_sel, row.hovered());
        let job = truncated(name, FontId::proportional(ROW), INK, width - 34.0);
        let g = p.layout_job(job);
        p.galley(
            egui::pos2(rect.min.x + 24.0, rect.center().y - g.size().y / 2.0),
            g,
            INK,
        );
        if row.clicked() {
            action = Action::PickGame(i);
        }
    }
    ui.add_space(10.0);
    let hint = if can_cancel {
        "Up/Down to move · Enter to choose · Esc to go back"
    } else {
        "Up/Down to move · Enter to choose"
    };
    ui.label(text(hint, META, INK_SOFT));
    action
}

#[derive(Clone, Copy)]
enum Icon {
    Up,
    Down,
    Left,
    Close,
}

/// A flat button with a drawn icon (and optional label after it).
fn chevron_button(
    ui: &mut egui::Ui,
    dir: Icon,
    label: Option<&str>,
    fg: Color32,
    hover: Color32,
) -> Response {
    let galley = label.map(|l| {
        ui.painter()
            .layout_no_wrap(l.to_owned(), FontId::proportional(BODY), fg)
    });
    let text_w = galley.as_ref().map_or(0.0, |g| g.size().x + 6.0);
    let size = Vec2::new(28.0 + text_w, 28.0);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    if ui.is_rect_visible(rect) {
        let p = ui.painter();
        if resp.hovered() || resp.has_focus() {
            p.rect_filled(rect, CornerRadius::same(6), hover);
        }
        let c = egui::pos2(rect.min.x + 14.0, rect.center().y);
        let v = Vec2::new;
        let segments = match dir {
            Icon::Up => [[v(-5.0, 2.5), v(0.0, -2.5)], [v(0.0, -2.5), v(5.0, 2.5)]],
            Icon::Down => [[v(-5.0, -2.5), v(0.0, 2.5)], [v(0.0, 2.5), v(5.0, -2.5)]],
            Icon::Left => [[v(2.5, -5.0), v(-2.5, 0.0)], [v(-2.5, 0.0), v(2.5, 5.0)]],
            Icon::Close => [[v(-4.5, -4.5), v(4.5, 4.5)], [v(-4.5, 4.5), v(4.5, -4.5)]],
        };
        let stroke = Stroke::new(1.8, fg);
        for [a, b] in segments {
            p.line_segment([c + a, c + b], stroke);
        }
        if let Some(g) = galley {
            let pos = egui::pos2(rect.min.x + 26.0, rect.center().y - g.size().y / 2.0);
            p.galley(pos, g, fg);
        }
    }
    resp
}

fn truncated(s: &str, font: FontId, color: Color32, width: f32) -> LayoutJob {
    let mut job = LayoutJob::simple_singleline(s.to_owned(), font, color);
    job.wrap = TextWrapping::truncate_at_width(width.max(10.0));
    job
}

fn missing_pack(ui: &mut egui::Ui, msg: &str) {
    ui.add_space(8.0);
    ui.label(strong("No knowledge pack loaded", TITLE, INK));
    red_rule(ui);
    ui.label(text(msg, BODY, INK));
    ui.add_space(8.0);
    ui.label(text(
        "Pass --pack PATH, set OA_PACK, or put data/stardew/stardew.pack.sqlite next to the \
         executable or in the current directory, then restart.",
        BODY,
        INK_SOFT,
    ));
}

/// The index card's red header rule, under a title.
fn red_rule(ui: &mut egui::Ui) {
    let (r, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 8.0), Sense::hover());
    ui.painter()
        .hline(r.x_range(), r.center().y, Stroke::new(2.0, RED_RULE));
}

/// A blue ruled line under the last row.
fn ruled(ui: &mut egui::Ui) {
    let (r, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 5.0), Sense::hover());
    ui.painter().hline(
        r.x_range(),
        ui.painter().round_to_pixel_center(r.center().y),
        Stroke::new(1.0, RULE),
    );
}

fn list(ui: &mut egui::Ui, st: &mut AppState, backend: &dyn Backend) {
    let edit = egui::TextEdit::singleline(&mut st.query)
        .hint_text(text("Search villagers, items, places…", INPUT, INK_SOFT))
        .desired_width(f32::INFINITY)
        .font(FontId::proportional(INPUT))
        .text_color(INK)
        .margin(Margin::symmetric(10, 7));
    let resp = ui.add(edit);
    if std::mem::take(&mut st.focus_search) {
        resp.request_focus();
    }
    if resp.changed() {
        st.sync_query(backend);
    }
    if let Some(e) = &st.error {
        ui.add_space(6.0);
        warn_strip(ui, e);
    }
    ui.add_space(8.0);

    if st.results.is_empty() {
        ui.add_space(6.0);
        if st.query.trim().is_empty() {
            ui.label(strong("Look something up", ROW, INK));
            ui.add_space(2.0);
            ui.label(text(
                "Type a villager, item or place, like “parsnip” or “abigail”. \
                 Typos are fine.",
                BODY,
                INK_SOFT,
            ));
            ui.add_space(10.0);
            key_hints(ui);
        } else {
            ui.label(strong(
                format!("Nothing matches “{}”", st.query.trim()),
                ROW,
                INK,
            ));
            ui.add_space(2.0);
            ui.label(text(
                "Try fewer letters or another spelling.",
                BODY,
                INK_SOFT,
            ));
        }
        return;
    }

    let scroll = std::mem::take(&mut st.scroll_to_selected);
    let mut clicked = None;
    // With pictures, names move right of a 32 px icon column.
    let text_x = if st.has_images { 64.0 } else { 24.0 };
    let ctx = ui.ctx().clone();
    let hints_h = 22.0;
    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .max_height((ui.available_height() - hints_h).max(60.0))
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            let width = ui.available_width();
            for (i, hit) in st.results.iter().enumerate() {
                let (rect, row) = ui.allocate_exact_size(Vec2::new(width, 48.0), Sense::click());
                let selected = i == st.selected;
                if ui.is_rect_visible(rect) {
                    let p = ui.painter();
                    row_background(p, rect, selected, row.hovered());
                    let chip_w = chip(p, rect.right_center() - Vec2::new(6.0, 0.0), hit.kind);
                    let text_w = (width - text_x - chip_w - 14.0).max(40.0);
                    if let Some(tex) = picture(&ctx, st, backend, &hit.id) {
                        let icon = Rect::from_min_size(
                            rect.left_top() + Vec2::new(24.0, 8.0),
                            Vec2::splat(32.0),
                        );
                        paint_picture(p, &tex, icon);
                    }
                    let name = truncated(&hit.name, FontId::proportional(ROW), INK, text_w);
                    p.galley(
                        rect.left_top() + Vec2::new(text_x, 6.0),
                        p.layout_job(name),
                        INK,
                    );
                    if let Some(s) = &hit.summary {
                        let sum = truncated(s, FontId::proportional(META), INK_SOFT, text_w);
                        p.galley(
                            rect.left_top() + Vec2::new(text_x, 27.0),
                            p.layout_job(sum),
                            INK_SOFT,
                        );
                    }
                }
                if selected && scroll {
                    row.scroll_to_me(Some(Align::Center));
                }
                if row.clicked() {
                    clicked = Some(i);
                }
            }
        });
    ui.add_space(4.0);
    key_hints(ui);
    if let Some(i) = clicked {
        st.click_result(i, backend);
        ui.ctx().request_repaint(); // the state changed after drawing: show it
    }
}

/// Decoded pictures by "<game>\0<entity id>"; `None` = the pack has none.
type Pictures = std::collections::HashMap<String, Option<egui::TextureHandle>>;

/// The entity's picture as a texture, decoded once and then cached.
fn picture(
    ctx: &egui::Context,
    st: &AppState,
    backend: &dyn Backend,
    id: &str,
) -> Option<egui::TextureHandle> {
    if !st.has_images {
        return None;
    }
    let key = format!("{}\0{id}", st.pack_label.as_deref().unwrap_or(""));
    let cache = egui::Id::unique("oa_pictures");
    if let Some(hit) = ctx.data_mut(|d| {
        d.get_temp_mut_or_default::<Pictures>(cache)
            .get(&key)
            .cloned()
    }) {
        return hit;
    }
    let tex = backend
        .image(id)
        .ok()
        .flatten()
        .and_then(|png| image::load_from_memory(&png).ok())
        .map(|img| {
            let rgba = img.to_rgba8();
            let size = [rgba.width() as usize, rgba.height() as usize];
            let pixels = egui::ColorImage::from_rgba_unmultiplied(size, rgba.as_raw());
            ctx.load_texture(key.clone(), pixels, egui::TextureOptions::LINEAR)
        });
    ctx.data_mut(|d| {
        let map = d.get_temp_mut_or_default::<Pictures>(cache);
        if map.len() >= 512 {
            map.clear(); // keeps texture memory small over a long session
        }
        map.insert(key, tex.clone());
    });
    tex
}

/// Draw `tex` fitted (aspect kept) and centred in `rect`.
fn paint_picture(p: &egui::Painter, tex: &egui::TextureHandle, rect: Rect) {
    let size = tex.resolution_vec2();
    let scale = (rect.width() / size.x).min(rect.height() / size.y);
    let fitted = Rect::from_center_size(rect.center(), size * scale);
    let uv = Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
    p.image(tex.id(), fitted, uv, Color32::WHITE);
}

fn key_hints(ui: &mut egui::Ui) {
    ui.label(text(
        "Up/Down to move · Enter to open · Esc to fold",
        META,
        INK_SOFT,
    ));
}

/// Kind chip with its right edge at `right_center`. Returns its width.
fn chip(p: &egui::Painter, right_center: egui::Pos2, kind: EntityKind) -> f32 {
    let c = kind_color(kind);
    let g = p.layout_no_wrap(state::kind_badge(kind).to_owned(), bold(10.5), c);
    let size = g.size() + Vec2::new(12.0, 4.0);
    let rect = Rect::from_min_size(right_center - Vec2::new(size.x, size.y / 2.0), size);
    p.rect_filled(rect, CornerRadius::same(4), on_paper(c, 0.13));
    p.galley(rect.center() - g.size() / 2.0, g, c);
    size.x
}

fn chip_ui(ui: &mut egui::Ui, kind: EntityKind) {
    let g = ui.painter().layout_no_wrap(
        state::kind_badge(kind).to_owned(),
        bold(10.5),
        Color32::WHITE,
    );
    let (rect, _) = ui.allocate_exact_size(g.size() + Vec2::new(12.0, 4.0), Sense::hover());
    chip(ui.painter(), rect.right_center(), kind);
}

fn warn_strip(ui: &mut egui::Ui, msg: &str) {
    egui::Frame::new()
        .fill(WARN_TINT)
        .stroke(Stroke::new(1.0, on_paper(WARN_INK, 0.35)))
        .corner_radius(CornerRadius::same(6))
        .inner_margin(Margin::symmetric(10, 6))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(text(msg, META, WARN_INK));
        });
}

fn detail(ui: &mut egui::Ui, st: &mut AppState, backend: &dyn Backend) {
    let mut go_back = false;
    let mut open: Option<String> = None;
    let mut where_changed = false;
    let unreviewed = st.unreviewed;
    let has_schedules = st.has_schedules;
    let attribution = st.attribution.clone();
    let tex = st
        .current_detail()
        .and_then(|d| picture(ui.ctx(), st, backend, &d.entity.id));
    // Split borrows: the detail is read-only, the where-now inputs are edited.
    let AppState {
        stack,
        where_now,
        where_result,
        ..
    } = st;
    let Some(state::Screen::Detail(d)) = stack.last() else {
        return;
    };
    let d: &Detail = d;

    ui.horizontal(|ui| {
        if chevron_button(ui, Icon::Left, Some("Back"), INK_SOFT, HOVER)
            .on_hover_text("Back (Esc)")
            .clicked()
        {
            go_back = true;
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            chip_ui(ui, d.entity.kind);
        });
    });
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        if let Some(tex) = &tex {
            let (rect, _) = ui.allocate_exact_size(Vec2::splat(48.0), Sense::hover());
            paint_picture(ui.painter(), tex, rect);
            ui.add_space(4.0);
        }
        ui.add(egui::Label::new(strong(&d.entity.name, TITLE, INK)).wrap());
    });
    red_rule(ui);
    // CJK aliases stay searchable but the bundled fonts can't draw them.
    let aliases: Vec<&str> = d
        .entity
        .aliases
        .iter()
        .map(String::as_str)
        .filter(|a| a.chars().all(|c| (c as u32) < 0x2E80))
        .collect();
    if !aliases.is_empty() {
        ui.label(text(
            format!("Also called {}", aliases.join(", ")),
            META,
            INK_SOFT,
        ));
    }

    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            if let Some(s) = &d.entity.summary {
                ui.add_space(2.0);
                ui.add(egui::Label::new(text(s, BODY, INK)).wrap());
            }
            if d.is_npc() && has_schedules {
                ui.add_space(10.0);
                where_changed = where_now_panel(ui, where_now, where_result);
            }
            if !d.ext_rows.is_empty() {
                ui.add_space(14.0);
                ui.label(caps("Facts", INK_SOFT));
                ui.add_space(2.0);
                let label_w = (ui.available_width() * 0.36).clamp(90.0, 170.0);
                for (k, v) in &d.ext_rows {
                    ui.horizontal_top(|ui| {
                        ui.allocate_ui_with_layout(
                            Vec2::new(label_w, 0.0),
                            Layout::top_down(Align::Min),
                            |ui| {
                                ui.set_width(label_w);
                                ui.add(egui::Label::new(text(k, META + 0.5, INK_SOFT)).wrap());
                            },
                        );
                        ui.add(egui::Label::new(text(v, BODY, INK)).wrap());
                    });
                    ruled(ui);
                }
            }
            for g in &d.relations {
                ui.add_space(14.0);
                ui.label(caps(&format!("{}  {}", g.label, g.items.len()), INK_SOFT));
                ui.add_space(2.0);
                for item in &g.items {
                    ui.horizontal_wrapped(|ui| {
                        let r = &item.view;
                        let link = ui
                            .add(
                                egui::Label::new(text(&r.other_name, BODY, LINK))
                                    .sense(Sense::click()),
                            )
                            .on_hover_cursor(egui::CursorIcon::PointingHand);
                        if link.hovered() {
                            let y = link.rect.max.y - 1.0;
                            ui.painter()
                                .hline(link.rect.x_range(), y, Stroke::new(1.0, LINK));
                        }
                        if link.clicked() {
                            open = Some(r.other_id.clone());
                        }
                        chip_ui(ui, r.other_kind);
                        if let Some(t) = &item.data_text {
                            ui.label(text(t, META, INK_SOFT));
                        }
                    });
                    ruled(ui);
                }
            }
            if let Some(e) = &d.relations_error {
                ui.add_space(8.0);
                warn_strip(ui, e);
            }
            ui.add_space(16.0);
            let p = &d.entity.provenance;
            ui.label(caps("Source", INK_SOFT));
            ui.add_space(2.0);
            ui.label(text(
                format!(
                    "{} · {} · confidence {:.0}%",
                    p.source_type.as_str(),
                    p.retrieved_at,
                    p.confidence * 100.0
                ),
                META,
                INK_SOFT,
            ));
            ui.add(egui::Label::new(text(&p.source_url, META, INK_SOFT)).wrap());
            if let Some(a) = &attribution {
                ui.add(egui::Label::new(text(a, META, INK_SOFT)).wrap());
            }
            if unreviewed {
                ui.add_space(8.0);
                warn_strip(
                    ui,
                    "Unreviewed data: generated automatically and may contain mistakes. \
                     Check the source before relying on it.",
                );
            }
            ui.add_space(6.0);
        });

    // State changes made after drawing need one more pass to show up.
    let changed = if go_back {
        st.back();
        true
    } else if let Some(id) = open {
        st.open(&id, backend);
        true
    } else {
        where_changed && st.refresh_where_now(backend)
    };
    if changed {
        ui.ctx().request_repaint();
    }
}

/// One option of a segmented control; the selected one is filled with `color`.
fn segment(ui: &mut egui::Ui, selected: bool, label: &str, color: Color32) -> Response {
    let (fill, fg, stroke) = if selected {
        (color, PAPER, color)
    } else {
        (PAPER, INK, RULE_STRONG)
    };
    let font = if selected {
        bold(META + 0.5)
    } else {
        FontId::proportional(META + 0.5)
    };
    ui.add(
        egui::Button::new(RichText::new(label).font(font).color(fg))
            .fill(fill)
            .stroke(Stroke::new(1.0, stroke))
            .corner_radius(CornerRadius::same(6))
            .min_size(Vec2::new(0.0, 26.0)),
    )
}

fn small_field(ui: &mut egui::Ui, label: &str, value: &mut String, width: f32, hint: &str) -> bool {
    ui.label(text(label, META + 0.5, INK_SOFT));
    ui.add(
        egui::TextEdit::singleline(value)
            .desired_width(width)
            .font(FontId::proportional(BODY))
            .text_color(INK)
            .hint_text(text(hint, BODY, INK_SOFT))
            .margin(Margin::symmetric(6, 4)),
    )
    .changed()
}

/// Returns whether any input changed.
fn where_now_panel(
    ui: &mut egui::Ui,
    w: &mut state::WhereNowInputs,
    result: &WhereNowResult,
) -> bool {
    let mut changed = false;
    egui::Frame::new()
        .fill(PAPER_DEEP)
        .stroke(Stroke::new(1.0, RULE_STRONG))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(Margin::same(12))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(caps("Where now?", INK_SOFT));
            ui.add_space(6.0);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                for s in Season::ALL {
                    if segment(ui, w.season == s, &capitalize(s.as_str()), season_color(s))
                        .clicked()
                        && w.season != s
                    {
                        w.season = s;
                        changed = true;
                    }
                }
            });
            ui.add_space(4.0);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                for x in Weather::ALL {
                    if segment(ui, w.weather == x, &capitalize(x.as_str()), INK_SOFT).clicked()
                        && w.weather != x
                    {
                        w.weather = x;
                        changed = true;
                    }
                }
            });
            ui.add_space(6.0);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                changed |= small_field(ui, "Day", &mut w.day, 30.0, "1");
                ui.add_space(6.0);
                changed |= small_field(ui, "Time", &mut w.time, 70.0, "12:00");
                ui.add_space(6.0);
                changed |= small_field(ui, "Hearts", &mut w.hearts, 30.0, "–");
            });
            ui.add_space(10.0);
            match result {
                WhereNowResult::Pending => {}
                WhereNowResult::Unknown => {
                    ui.label(strong("No schedule rule matches", ROW, INK));
                    ui.label(text("Try another day, time or weather.", META, INK_SOFT));
                }
                WhereNowResult::Error(e) => {
                    warn_strip(ui, e);
                }
                WhereNowResult::Found(r) => {
                    let mut place = r.location_name.clone();
                    if let (Some(x), Some(y)) = (r.x, r.y) {
                        place.push_str(&format!("  ({x}, {y})"));
                    }
                    ui.add(egui::Label::new(strong(place, PLACE, INK)).wrap());
                    if let Some(n) = &r.note {
                        ui.add(egui::Label::new(text(n, BODY, INK_SOFT)).wrap());
                    }
                    ui.add_space(6.0);
                    // Labelled segments, like a ticket: SINCE | UNTIL | RULE.
                    let mut rule = format!("{} (priority {})", r.rule_label, r.rule_priority);
                    if let Some(f) = &r.festival {
                        rule.push_str(&format!(" · {f}"));
                    }
                    let since = match r.since {
                        Some(a) => state::format_time(a),
                        None => "at home".to_owned(),
                    };
                    let until = r.until.map_or("–".to_owned(), state::format_time);
                    ui.horizontal_top(|ui| {
                        ui.spacing_mut().item_spacing.x = 18.0;
                        for (label, value) in [("Since", since), ("Until", until), ("Rule", rule)] {
                            ui.vertical(|ui| {
                                ui.label(caps(label, INK_SOFT));
                                ui.label(text(value, BODY, INK));
                            });
                        }
                    });
                    ui.add_space(4.0);
                    ui.label(text(
                        format!(
                            "{} · confidence {:.0}%",
                            r.source_type.as_str(),
                            r.confidence * 100.0
                        ),
                        META,
                        INK_SOFT,
                    ));
                }
            }
        });
    changed
}

#[cfg(test)]
mod tests {
    use super::*;

    /// WCAG relative luminance contrast ratio.
    fn contrast(a: Color32, b: Color32) -> f32 {
        let lum = |c: Color32| {
            let f = |v: u8| {
                let v = v as f32 / 255.0;
                if v <= 0.03928 {
                    v / 12.92
                } else {
                    ((v + 0.055) / 1.055).powf(2.4)
                }
            };
            0.2126 * f(c.r()) + 0.7152 * f(c.g()) + 0.0722 * f(c.b())
        };
        let (x, y) = (lum(a), lum(b));
        (x.max(y) + 0.05) / (x.min(y) + 0.05)
    }

    #[test]
    fn text_colours_meet_contrast() {
        for (fg, bg) in [
            (INK, PAPER),
            (INK_SOFT, PAPER),
            (INK_SOFT, PAPER_DEEP),
            (INK_SOFT, PIN_TINT),
            (LINK, PAPER),
            (ON_CORK, CORK),
            (ON_CORK, CORK_HOVER),
            (ON_CORK_SOFT, CORK),
            (WARN_INK, WARN_TINT),
            (PAPER, INK_SOFT),
        ] {
            assert!(
                contrast(fg, bg) >= 4.5,
                "{fg:?} on {bg:?}: {}",
                contrast(fg, bg)
            );
        }
        for k in [
            EntityKind::Npc,
            EntityKind::Item,
            EntityKind::Location,
            EntityKind::Recipe,
            EntityKind::Quest,
        ] {
            let c = kind_color(k);
            assert!(contrast(c, on_paper(c, 0.13)) >= 4.5, "{k:?} chip");
        }
        for s in Season::ALL {
            assert!(contrast(PAPER, season_color(s)) >= 4.5, "{s:?} segment");
        }
    }
}
