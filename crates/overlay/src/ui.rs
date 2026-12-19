//! Drawing only. All decisions live in `state.rs`; this file maps state to
//! widgets and widget events back to state calls.
//!
//! Look: a game's instruction booklet. A black bar (the whole window when
//! folded) carries the loaded game's colour as a square band; the page is
//! plain booklet stock with black ink, inverted section badges on a heavy
//! rule, and ruled rows. The game's colour is the only other ink, and it marks
//! the one live thing: the band, the selected row, the active choice.

use crate::backend::Backend;
use crate::state::{self, Action, AppState, Detail, NavKey, WhereNowResult};
use eframe::egui::{
    self,
    text::{LayoutJob, TextFormat, TextWrapping},
    Align, Color32, CornerRadius, FontFamily, FontId, Key, Layout, Margin, Modifiers, Rect,
    Response, RichText, Sense, Stroke, StrokeKind, UiBuilder, Vec2,
};
use oa_core::{EntityKind, Season, Weather};

// Palette: three values on the page (ink, page, the game's colour).
// Contrast on PAGE: INK 17:1, INK_SOFT 7:1; ON_BAR_SOFT 9:1 on BAR.
pub const PAGE: Color32 = Color32::from_rgb(0xfa, 0xfa, 0xf7);
pub const INK: Color32 = Color32::from_rgb(0x1a, 0x1a, 0x1a);
pub const INK_SOFT: Color32 = Color32::from_rgb(0x55, 0x55, 0x55);
pub const RULE: Color32 = Color32::from_rgb(0xd6, 0xd6, 0xd0);
pub const HOVER: Color32 = Color32::from_rgb(0xee, 0xee, 0xe8);
pub const BAR: Color32 = INK;
const BAR_HOVER: Color32 = Color32::from_rgb(0x36, 0x36, 0x36);
const ON_BAR: Color32 = Color32::WHITE;
const ON_BAR_SOFT: Color32 = Color32::from_rgb(0xb8, 0xb8, 0xb8);

// Type scale (Atkinson Hyperlegible, ~1.15 steps).
const META: f32 = 12.5;
const BODY: f32 = 14.5;
const ROW: f32 = 16.0;
const INPUT: f32 = 17.0;
const PLACE: f32 = 19.0;
const TITLE: f32 = 22.0;

const PAD: i8 = 16;
/// Heavy rule under section heads, as in a printed booklet.
const HEAVY: f32 = 3.0;
/// Outline weight of badges, boxes and the search field.
const LINE: f32 = 1.5;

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

/// Bold spaced capitals for sub-heads ("FACTS", "WHERE NOW?").
fn caps(s: &str, size: f32, color: Color32) -> LayoutJob {
    let mut job = LayoutJob::default();
    job.append(
        &s.to_uppercase(),
        0.0,
        TextFormat {
            font_id: bold(size),
            color,
            extra_letter_spacing: 0.8,
            ..Default::default()
        },
    );
    job
}

pub fn rgb(c: [u8; 3]) -> Color32 {
    Color32::from_rgb(c[0], c[1], c[2])
}

/// Ink for text on `bg`: white or INK, whichever reads better.
fn on(bg: Color32) -> Color32 {
    if contrast(Color32::WHITE, bg) >= contrast(INK, bg) {
        Color32::WHITE
    } else {
        INK
    }
}

/// WCAG relative luminance contrast ratio.
pub fn contrast(a: Color32, b: Color32) -> f32 {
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

fn capitalize(s: &str) -> String {
    let mut c = s.chars();
    c.next()
        .map(|f| f.to_uppercase().chain(c).collect())
        .unwrap_or_default()
}

/// First letter of a game's name, for its colour band.
fn initial(name: &str) -> String {
    name.chars()
        .find(|c| c.is_alphanumeric())
        .map(|c| c.to_uppercase().collect())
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
/// `games` lists every game's name and colour, for the picker.
pub fn draw(
    ui: &mut egui::Ui,
    st: &mut AppState,
    backend: Option<&dyn Backend>,
    missing: Option<&str>,
    games: &[(String, [u8; 3])],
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

    ui.painter().rect_filled(full, CornerRadius::ZERO, PAGE);
    ui.painter().rect_stroke(
        full,
        CornerRadius::ZERO,
        Stroke::new(1.0, INK),
        StrokeKind::Inside,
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
                top: 14,
                bottom: 12,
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

/// The black bar: the game's colour band, name, game switch, hotkey, fold and
/// close. Doubles as the drag handle. Returns `Fold`/`Unfold` for the toggle
/// (button, or a click on the folded bar) and `ChooseGame` for the game name.
fn bar(ui: &mut egui::Ui, rect: Rect, st: &AppState, unfolded: bool, switchable: bool) -> Action {
    let handle = ui.interact(rect, ui.scope_id().with("bar"), Sense::click_and_drag());
    if handle.drag_started() {
        ui.ctx().send_viewport_cmd(egui::ViewportCommand::StartDrag);
    }
    let fill = if !unfolded && handle.hovered() {
        BAR_HOVER
    } else {
        BAR
    };
    let p = ui.painter();
    p.rect_filled(rect, CornerRadius::ZERO, fill);
    // The band: a square of the game's colour with its initial.
    let band = Rect::from_min_size(rect.min, Vec2::splat(rect.height()));
    if let Some(name) = &st.pack_label {
        let accent = rgb(st.accent);
        p.rect_filled(band, CornerRadius::ZERO, accent);
        let g = p.layout_no_wrap(initial(name), bold(18.0), on(accent));
        p.galley(band.center() - g.size() / 2.0, g, on(accent));
    }

    let mut toggle = !unfolded && handle.clicked();
    let mut choose = false;
    let left = if st.pack_label.is_some() {
        band.max.x
    } else {
        rect.min.x
    };
    let inner = Rect::from_min_max(
        egui::pos2(left + 12.0, rect.min.y),
        egui::pos2(rect.max.x - 8.0, rect.max.y),
    );
    ui.scope_builder(
        UiBuilder::new()
            .max_rect(inner)
            .layout(Layout::left_to_right(Align::Center)),
        |ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            ui.add(egui::Label::new(strong("overlay-anything", 14.0, ON_BAR)).selectable(false));
            // Folded on a card: name what unfolding returns to.
            let context = match st.current_detail() {
                Some(d) if !unfolded => Some(d.entity.name.as_str()),
                _ => st.pack_label.as_deref(),
            };
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if icon_button(ui, Icon::Close, None, ON_BAR, BAR_HOVER)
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
                if icon_button(ui, dir, None, ON_BAR, BAR_HOVER)
                    .on_hover_text(tip)
                    .clicked()
                {
                    toggle = true;
                }
                ui.add(
                    egui::Label::new(text("Ctrl+Shift+Space", META, ON_BAR_SOFT)).selectable(false),
                );
                if unfolded && switchable {
                    let label = context.unwrap_or("Choose a game");
                    ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                        if icon_button(ui, Icon::Down, Some(label), ON_BAR_SOFT, BAR_HOVER)
                            .on_hover_text("Switch game")
                            .clicked()
                        {
                            choose = true;
                        }
                    });
                } else if let Some(c) = context {
                    let w = ui.available_width();
                    let job = truncated(c, FontId::proportional(META), ON_BAR_SOFT, w);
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

/// A booklet section head: an inverted badge, the title in capitals, and a
/// heavy rule. `badge` carries information (a count, the entry's kind).
fn section_head(ui: &mut egui::Ui, badge: Option<&str>, title: &str) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 10.0;
        if let Some(b) = badge {
            inverted_label(ui, b, 12.0);
        }
        ui.add(egui::Label::new(caps(title, PLACE, INK)).selectable(false));
    });
    heavy_rule(ui);
}

fn heavy_rule(ui: &mut egui::Ui) {
    ui.add_space(4.0);
    let (r, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), HEAVY), Sense::hover());
    ui.painter().rect_filled(r, CornerRadius::ZERO, INK);
    ui.add_space(10.0);
}

/// White-on-ink label ("TIP", "NOTE", a count, a kind).
fn inverted_label(ui: &mut egui::Ui, s: &str, size: f32) {
    let g = ui.painter().layout_no_wrap(s.to_owned(), bold(size), PAGE);
    let (rect, _) = ui.allocate_exact_size(g.size() + Vec2::new(10.0, 4.0), Sense::hover());
    ui.painter().rect_filled(rect, CornerRadius::ZERO, INK);
    ui.painter().galley(rect.center() - g.size() / 2.0, g, PAGE);
}

/// A ruled box with an inverted label: "TIP" for key hints, "NOTE" for
/// warnings, errors and unreviewed data.
fn boxed(ui: &mut egui::Ui, label: &str, msg: &str) {
    egui::Frame::new()
        .stroke(Stroke::new(LINE, INK))
        .inner_margin(Margin::symmetric(8, 6))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                inverted_label(ui, label, 11.0);
                ui.add(egui::Label::new(text(msg, META, INK)).wrap());
            });
        });
}

/// Row fill and rule. The selected row floods with `accent`.
fn row_background(p: &egui::Painter, rect: Rect, selected: bool, hovered: bool, accent: Color32) {
    if selected {
        p.rect_filled(rect, CornerRadius::ZERO, accent);
    } else if hovered {
        p.rect_filled(rect, CornerRadius::ZERO, HOVER);
    }
    p.hline(
        rect.x_range(),
        p.round_to_pixel_center(rect.max.y - 0.5),
        Stroke::new(1.0, RULE),
    );
}

/// "Choose a game": shown at startup with several packs, or from the bar.
/// Each row carries its game's colour; the selected row floods with it.
fn game_picker(
    ui: &mut egui::Ui,
    st: &mut AppState,
    games: &[(String, [u8; 3])],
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
    section_head(ui, Some(&games.len().to_string()), "Choose a game");
    let width = ui.available_width();
    ui.spacing_mut().item_spacing.y = 0.0;
    for (i, (name, accent)) in games.iter().enumerate() {
        let accent = rgb(*accent);
        let (rect, row) = ui.allocate_exact_size(Vec2::new(width, 46.0), Sense::click());
        let selected = i == st.game_sel;
        let p = ui.painter();
        row_background(p, rect, selected, row.hovered(), accent);
        let sq = Rect::from_min_size(
            egui::pos2(rect.min.x + 8.0, rect.center().y - 14.0),
            Vec2::splat(28.0),
        );
        p.rect_filled(sq, CornerRadius::ZERO, accent);
        if selected {
            p.rect_stroke(
                sq,
                CornerRadius::ZERO,
                Stroke::new(LINE, on(accent)),
                StrokeKind::Inside,
            );
        }
        let g = p.layout_no_wrap(initial(name), bold(15.0), on(accent));
        p.galley(sq.center() - g.size() / 2.0, g, on(accent));
        let fg = if selected { on(accent) } else { INK };
        let job = truncated(name, bold(ROW), fg, width - 56.0);
        let g = p.layout_job(job);
        p.galley(
            egui::pos2(rect.min.x + 48.0, rect.center().y - g.size().y / 2.0),
            g,
            fg,
        );
        if row.clicked() {
            action = Action::PickGame(i);
        }
    }
    ui.add_space(12.0);
    let hint = if can_cancel {
        "Up/Down to move · Enter to choose · Esc to go back"
    } else {
        "Up/Down to move · Enter to choose"
    };
    boxed(ui, "TIP", hint);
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
fn icon_button(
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
    let text_w = galley.as_ref().map_or(0.0, |g| g.size().x + 8.0);
    let size = Vec2::new(28.0 + text_w, 28.0);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    if ui.is_rect_visible(rect) {
        let p = ui.painter();
        if resp.hovered() || resp.has_focus() {
            p.rect_filled(rect, CornerRadius::ZERO, hover);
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
    section_head(ui, None, "No game pack");
    ui.label(text(msg, BODY, INK));
    ui.add_space(10.0);
    boxed(
        ui,
        "NOTE",
        "Put a data\\<game>\\<game>.pack.sqlite next to the executable or in the \
         current folder (or pass --pack PATH, or set OA_PACK), then restart.",
    );
}

/// A thin rule under a fact or relation row.
fn ruled(ui: &mut egui::Ui) {
    let (r, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 7.0), Sense::hover());
    ui.painter().hline(
        r.x_range(),
        ui.painter().round_to_pixel_center(r.center().y),
        Stroke::new(1.0, RULE),
    );
}

/// Sub-head inside a card: bold capitals, a count at the right margin.
fn sub_head(ui: &mut egui::Ui, title: &str, count: Option<usize>) {
    ui.horizontal(|ui| {
        ui.add(egui::Label::new(caps(title, 11.5, INK)).selectable(false));
        if let Some(n) = count {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.add(egui::Label::new(strong(n.to_string(), 11.5, INK)).selectable(false));
            });
        }
    });
    let (r, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 4.0), Sense::hover());
    ui.painter().hline(
        r.x_range(),
        ui.painter().round_to_pixel_center(r.center().y),
        Stroke::new(1.0, INK),
    );
}

fn list(ui: &mut egui::Ui, st: &mut AppState, backend: &dyn Backend) {
    let count = (!st.results.is_empty()).then(|| st.results.len().to_string());
    section_head(ui, count.as_deref(), "Look it up");
    let edit = egui::TextEdit::singleline(&mut st.query)
        .hint_text(text("Search people, items, places…", INPUT, INK_SOFT))
        .desired_width(f32::INFINITY)
        .font(FontId::proportional(INPUT))
        .text_color(INK)
        .margin(Margin::symmetric(10, 8));
    let resp = ui.add(edit);
    if std::mem::take(&mut st.focus_search) {
        resp.request_focus();
    }
    if resp.changed() {
        st.sync_query(backend);
    }
    if let Some(e) = &st.error {
        ui.add_space(8.0);
        boxed(ui, "NOTE", e);
    }
    ui.add_space(10.0);

    if st.results.is_empty() {
        if st.query.trim().is_empty() {
            ui.label(text(
                "Type a name: a person, an item or a place. Typos are fine.",
                BODY,
                INK,
            ));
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
        ui.add_space(12.0);
        key_hints(ui);
        return;
    }

    let scroll = std::mem::take(&mut st.scroll_to_selected);
    let mut clicked = None;
    let accent = rgb(st.accent);
    // With pictures, names move right of a 28 px picture column.
    let text_x = if st.has_images { 46.0 } else { 10.0 };
    let ctx = ui.ctx().clone();
    let hints_h = 46.0;
    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .max_height((ui.available_height() - hints_h).max(60.0))
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            let width = ui.available_width();
            for (i, hit) in st.results.iter().enumerate() {
                let (rect, row) = ui.allocate_exact_size(Vec2::new(width, 50.0), Sense::click());
                let selected = i == st.selected;
                if ui.is_rect_visible(rect) {
                    let p = ui.painter();
                    row_background(p, rect, selected, row.hovered(), accent);
                    let (fg, soft) = if selected {
                        (on(accent), on(accent))
                    } else {
                        (INK, INK_SOFT)
                    };
                    let badge_w = badge(
                        p,
                        rect.right_center() - Vec2::new(8.0, 0.0),
                        state::kind_badge(hit.kind),
                        fg,
                    );
                    let text_w = (width - text_x - badge_w - 18.0).max(40.0);
                    if let Some(tex) = picture(&ctx, st, backend, &hit.id) {
                        let icon = Rect::from_min_size(
                            egui::pos2(rect.min.x + 8.0, rect.center().y - 14.0),
                            Vec2::splat(28.0),
                        );
                        paint_picture(p, &tex, icon);
                    }
                    let name = truncated(&hit.name, bold(ROW), fg, text_w);
                    p.galley(
                        rect.left_top() + Vec2::new(text_x, 7.0),
                        p.layout_job(name),
                        fg,
                    );
                    if let Some(s) = &hit.summary {
                        let sum = truncated(s, FontId::proportional(META), soft, text_w);
                        p.galley(
                            rect.left_top() + Vec2::new(text_x, 28.0),
                            p.layout_job(sum),
                            soft,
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
    ui.add_space(8.0);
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
    boxed(ui, "TIP", "Up/Down to move · Enter to open · Esc to fold");
}

/// Outlined kind badge with its right edge at `right_center`. Returns its width.
fn badge(p: &egui::Painter, right_center: egui::Pos2, label: &str, fg: Color32) -> f32 {
    let g = p.layout_no_wrap(label.to_owned(), bold(10.5), fg);
    let size = g.size() + Vec2::new(10.0, 4.0);
    let rect = Rect::from_min_size(right_center - Vec2::new(size.x, size.y / 2.0), size);
    p.rect_stroke(
        rect,
        CornerRadius::ZERO,
        Stroke::new(LINE, fg),
        StrokeKind::Inside,
    );
    p.galley(rect.center() - g.size() / 2.0, g, fg);
    size.x
}

fn badge_ui(ui: &mut egui::Ui, kind: EntityKind) {
    let label = state::kind_badge(kind);
    let g = ui
        .painter()
        .layout_no_wrap(label.to_owned(), bold(10.5), INK);
    let (rect, _) = ui.allocate_exact_size(g.size() + Vec2::new(10.0, 4.0), Sense::hover());
    badge(ui.painter(), rect.right_center(), label, INK);
}

fn detail(ui: &mut egui::Ui, st: &mut AppState, backend: &dyn Backend) {
    let mut go_back = false;
    let mut open: Option<String> = None;
    let mut where_changed = false;
    let unreviewed = st.unreviewed;
    let has_schedules = st.has_schedules;
    let attribution = st.attribution.clone();
    let accent = rgb(st.accent);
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

    if icon_button(ui, Icon::Left, Some("Back"), INK, HOVER)
        .on_hover_text("Back (Esc)")
        .clicked()
    {
        go_back = true;
    }
    ui.add_space(6.0);
    // Entry head, like a section head: picture, inverted kind badge, name, heavy rule.
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 10.0;
        if let Some(tex) = &tex {
            let (rect, _) = ui.allocate_exact_size(Vec2::splat(48.0), Sense::hover());
            paint_picture(ui.painter(), tex, rect);
        }
        inverted_label(ui, state::kind_badge(d.entity.kind), 12.0);
        ui.add(egui::Label::new(strong(&d.entity.name, TITLE, INK)).wrap());
    });
    heavy_rule(ui);

    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| {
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
                ui.add_space(4.0);
            }
            if let Some(s) = &d.entity.summary {
                ui.add(egui::Label::new(text(s, BODY, INK)).wrap());
            }
            if d.is_npc() && has_schedules {
                ui.add_space(14.0);
                where_changed = where_now_panel(ui, where_now, where_result, accent);
            }
            if !d.ext_rows.is_empty() {
                ui.add_space(18.0);
                sub_head(ui, "Facts", None);
                ui.add_space(4.0);
                let label_w = (ui.available_width() * 0.4).clamp(90.0, 180.0);
                for (k, v) in &d.ext_rows {
                    // Spec-sheet rows: label left, value set tight to the right margin.
                    ui.horizontal_top(|ui| {
                        ui.allocate_ui_with_layout(
                            Vec2::new(label_w, 0.0),
                            Layout::top_down(Align::Min),
                            |ui| {
                                ui.set_width(label_w);
                                ui.add(egui::Label::new(text(k, BODY, INK_SOFT)).wrap());
                            },
                        );
                        ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
                            ui.add(egui::Label::new(text(v, BODY, INK)).wrap());
                        });
                    });
                    ruled(ui);
                }
            }
            for g in &d.relations {
                ui.add_space(18.0);
                sub_head(ui, g.label, Some(g.items.len()));
                ui.add_space(4.0);
                for item in &g.items {
                    ui.horizontal_wrapped(|ui| {
                        let r = &item.view;
                        let link = ui
                            .add(
                                egui::Label::new(strong(&r.other_name, BODY, INK))
                                    .sense(Sense::click()),
                            )
                            .on_hover_cursor(egui::CursorIcon::PointingHand);
                        if link.hovered() {
                            let y = link.rect.max.y - 1.0;
                            ui.painter()
                                .hline(link.rect.x_range(), y, Stroke::new(1.5, INK));
                        }
                        if link.clicked() {
                            open = Some(r.other_id.clone());
                        }
                        badge_ui(ui, r.other_kind);
                        if let Some(t) = &item.data_text {
                            ui.label(text(t, META, INK_SOFT));
                        }
                    });
                    ruled(ui);
                }
            }
            if let Some(e) = &d.relations_error {
                ui.add_space(8.0);
                boxed(ui, "NOTE", e);
            }
            ui.add_space(20.0);
            let p = &d.entity.provenance;
            sub_head(ui, "Source", None);
            ui.add_space(4.0);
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
                ui.add_space(10.0);
                boxed(
                    ui,
                    "NOTE",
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

/// One option of a segmented control; the selected one floods with `accent`.
fn segment(ui: &mut egui::Ui, selected: bool, label: &str, accent: Color32) -> Response {
    let (fill, fg, stroke) = if selected {
        (accent, on(accent), accent)
    } else {
        (PAGE, INK, INK)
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
            .corner_radius(CornerRadius::ZERO)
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
    accent: Color32,
) -> bool {
    let mut changed = false;
    egui::Frame::new()
        .stroke(Stroke::new(LINE, INK))
        .inner_margin(Margin::same(12))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.add(egui::Label::new(caps("Where now?", 11.5, INK)).selectable(false));
            ui.add_space(8.0);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                for s in Season::ALL {
                    if segment(ui, w.season == s, &capitalize(s.as_str()), accent).clicked()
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
                    // "Sun" next to the seasons reads as Sunday.
                    let label = match x {
                        Weather::Sun => "Sunny".to_owned(),
                        _ => capitalize(x.as_str()),
                    };
                    if segment(ui, w.weather == x, &label, accent).clicked() && w.weather != x {
                        w.weather = x;
                        changed = true;
                    }
                }
            });
            ui.add_space(8.0);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                changed |= small_field(ui, "Day", &mut w.day, 30.0, "1");
                if let Ok(day) = w.day.trim().parse::<u8>() {
                    let wd = oa_core::Weekday::from_day_of_month(day);
                    ui.label(text(capitalize(wd.as_str()), META + 0.5, INK_SOFT));
                }
                ui.add_space(6.0);
                changed |= small_field(ui, "Time", &mut w.time, 70.0, "12:00");
                ui.add_space(6.0);
                changed |= small_field(ui, "Hearts", &mut w.hearts, 30.0, "–");
            });
            ui.add_space(12.0);
            match result {
                WhereNowResult::Pending => {}
                WhereNowResult::Unknown => {
                    ui.label(strong("No schedule rule matches", ROW, INK));
                    ui.label(text("Try another day, time or weather.", META, INK_SOFT));
                }
                WhereNowResult::Error(e) => boxed(ui, "NOTE", e),
                WhereNowResult::Found(r) => {
                    let mut place = r.location_name.clone();
                    if let (Some(x), Some(y)) = (r.x, r.y) {
                        place.push_str(&format!("  ({x}, {y})"));
                    }
                    ui.add(egui::Label::new(strong(place, PLACE, INK)).wrap());
                    if let Some(n) = &r.note {
                        ui.add(egui::Label::new(text(n, BODY, INK_SOFT)).wrap());
                    }
                    ui.add_space(8.0);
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
                                ui.add(
                                    egui::Label::new(caps(label, 10.5, INK_SOFT)).selectable(false),
                                );
                                ui.label(text(value, BODY, INK));
                            });
                        }
                    });
                    ui.add_space(6.0);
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

    #[test]
    fn text_colours_meet_contrast() {
        for (fg, bg) in [
            (INK, PAGE),
            (INK_SOFT, PAGE),
            (INK_SOFT, HOVER),
            (INK, HOVER),
            (ON_BAR, BAR),
            (ON_BAR, BAR_HOVER),
            (ON_BAR_SOFT, BAR),
            (ON_BAR_SOFT, BAR_HOVER),
            (PAGE, INK),
        ] {
            assert!(
                contrast(fg, bg) >= 4.5,
                "{fg:?} on {bg:?}: {}",
                contrast(fg, bg)
            );
        }
        // Every game colour, fallback or the packs' own, carries its text.
        for c in state::ACCENTS
            .iter()
            .chain(&[[0x3d, 0x7a, 0x2a], [0x33, 0x65, 0x8a]])
        {
            let a = rgb(*c);
            assert!(contrast(on(a), a) >= 4.5, "{a:?}: {}", contrast(on(a), a));
        }
        // A light pack colour gets ink, not white.
        assert_eq!(on(Color32::from_rgb(0xf5, 0xd6, 0x4c)), INK);
    }
}
