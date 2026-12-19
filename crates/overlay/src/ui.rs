//! Drawing only. All decisions live in `state.rs`; this file maps state to
//! widgets and widget events back to state calls.

use crate::backend::Backend;
use crate::state::{self, Action, AppState, Detail, NavKey, WhereNowResult};
use eframe::egui::{
    self,
    text::{LayoutJob, TextWrapping},
    Align, Align2, Color32, CornerRadius, FontId, Key, Margin, Modifiers, RichText, Sense, Stroke,
    Vec2,
};
use oa_core::{EntityKind, Season, Weather};

const BG: Color32 = Color32::from_rgba_premultiplied(18, 20, 26, 236);
const ROW_SEL: Color32 = Color32::from_rgb(46, 58, 84);
const ROW_HOVER: Color32 = Color32::from_rgb(34, 38, 50);
const WEAK: Color32 = Color32::from_gray(150);
const STRONG: Color32 = Color32::from_gray(235);
const ACCENT: Color32 = Color32::from_rgb(140, 180, 255);
const WARN: Color32 = Color32::from_rgb(240, 190, 90);

/// Panel frame drawn on the transparent window.
pub fn panel_frame() -> egui::Frame {
    egui::Frame::new()
        .fill(BG)
        .corner_radius(CornerRadius::same(10))
        .inner_margin(Margin::same(10))
        .stroke(Stroke::new(1.0, Color32::from_gray(60)))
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

/// Draw one frame. Returns the side effect the shell must perform.
pub fn draw(
    ui: &mut egui::Ui,
    st: &mut AppState,
    backend: Option<&dyn Backend>,
    missing: Option<&str>,
) -> Action {
    let mut action = Action::None;
    if take_local_toggle(ui) {
        action = Action::Hide;
    }
    let keys = take_nav_keys(ui);

    panel_frame().show(ui, |ui| {
        ui.set_min_size(ui.available_size());
        header(ui, st);
        let Some(backend) = backend else {
            if keys.contains(&NavKey::Esc) {
                action = Action::Hide;
            }
            missing_pack(ui, missing.unwrap_or("?"));
            return;
        };
        for k in keys {
            if st.handle_key(k, backend) == Action::Hide {
                action = Action::Hide;
            }
        }
        if st.in_detail() {
            detail(ui, st, backend);
        } else {
            list(ui, st, backend);
        }
    });
    action
}

fn header(ui: &mut egui::Ui, st: &AppState) {
    // The window has no decorations: the header row doubles as a drag handle.
    let resp = ui
        .horizontal(|ui| {
            ui.label(RichText::new("overlay-anything").strong().color(ACCENT));
            if let Some(p) = &st.pack_label {
                ui.label(RichText::new(p).small().color(WEAK));
            }
            ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                ui.label(RichText::new("Ctrl+Shift+Space").small().color(WEAK));
            });
        })
        .response
        .interact(Sense::drag());
    if resp.drag_started() {
        ui.ctx().send_viewport_cmd(egui::ViewportCommand::StartDrag);
    }
    ui.add_space(4.0);
}

fn missing_pack(ui: &mut egui::Ui, msg: &str) {
    ui.add_space(20.0);
    ui.label(
        RichText::new("No knowledge pack loaded")
            .heading()
            .color(WARN),
    );
    ui.add_space(8.0);
    ui.label(RichText::new(msg).color(STRONG));
    ui.add_space(8.0);
    ui.label(
        RichText::new(
            "Pass --pack PATH, set OA_PACK, or put data/stardew/stardew.pack.sqlite next to the executable \
             or in the current directory. Esc hides this window.",
        )
        .color(WEAK),
    );
}

fn list(ui: &mut egui::Ui, st: &mut AppState, backend: &dyn Backend) {
    let edit = egui::TextEdit::singleline(&mut st.query)
        .hint_text("Search NPCs, items, places…")
        .desired_width(f32::INFINITY)
        .font(FontId::proportional(17.0));
    let resp = ui.add(edit);
    if std::mem::take(&mut st.focus_search) {
        resp.request_focus();
    }
    if resp.changed() {
        st.sync_query(backend);
    }
    if let Some(e) = &st.error {
        ui.label(RichText::new(e).color(WARN));
    }
    ui.add_space(6.0);

    if st.results.is_empty() {
        let hint = if st.query.trim().is_empty() {
            "Type to search. Up/Down to move, Enter to open, Esc to hide."
        } else {
            "No results."
        };
        ui.label(RichText::new(hint).color(WEAK));
        return;
    }

    let scroll = std::mem::take(&mut st.scroll_to_selected);
    let mut clicked = None;
    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            let width = ui.available_width();
            for (i, hit) in st.results.iter().enumerate() {
                let (rect, row) = ui.allocate_exact_size(Vec2::new(width, 42.0), Sense::click());
                let selected = i == st.selected;
                if ui.is_rect_visible(rect) {
                    let p = ui.painter();
                    if selected || row.hovered() {
                        p.rect_filled(
                            rect,
                            CornerRadius::same(6),
                            if selected { ROW_SEL } else { ROW_HOVER },
                        );
                    }
                    let badge = state::kind_badge(hit.kind);
                    p.text(
                        rect.right_top() + Vec2::new(-8.0, 5.0),
                        Align2::RIGHT_TOP,
                        badge,
                        FontId::monospace(10.0),
                        kind_color(hit.kind),
                    );
                    let text_w = (width - 72.0).max(40.0);
                    p.galley(
                        rect.left_top() + Vec2::new(8.0, 3.0),
                        one_line(&hit.name, 15.0, STRONG, text_w, p),
                        STRONG,
                    );
                    if let Some(s) = &hit.summary {
                        p.galley(
                            rect.left_top() + Vec2::new(8.0, 22.0),
                            one_line(s, 12.0, WEAK, width - 16.0, p),
                            WEAK,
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
    if let Some(i) = clicked {
        st.click_result(i, backend);
        ui.ctx().request_repaint(); // the state changed after drawing: show it
    }
}

fn one_line(
    text: &str,
    size: f32,
    color: Color32,
    width: f32,
    p: &egui::Painter,
) -> std::sync::Arc<egui::Galley> {
    let mut job = LayoutJob::simple_singleline(text.to_owned(), FontId::proportional(size), color);
    job.wrap = TextWrapping::truncate_at_width(width);
    p.layout_job(job)
}

fn kind_color(kind: EntityKind) -> Color32 {
    match kind {
        EntityKind::Npc => Color32::from_rgb(255, 160, 190),
        EntityKind::Item => Color32::from_rgb(150, 220, 140),
        EntityKind::Location => Color32::from_rgb(140, 190, 255),
        EntityKind::Recipe => Color32::from_rgb(240, 200, 120),
        EntityKind::Quest => Color32::from_rgb(200, 160, 255),
    }
}

fn detail(ui: &mut egui::Ui, st: &mut AppState, backend: &dyn Backend) {
    let mut go_back = false;
    let mut open: Option<String> = None;
    let mut where_changed = false;
    let unreviewed = st.unreviewed;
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
        if ui.button("< Back").clicked() {
            go_back = true;
        }
        ui.label(
            RichText::new(state::kind_badge(d.entity.kind))
                .monospace()
                .color(kind_color(d.entity.kind)),
        );
    });
    ui.add_space(2.0);
    ui.label(RichText::new(&d.entity.name).heading().color(STRONG));
    if !d.entity.aliases.is_empty() {
        ui.label(
            RichText::new(format!("Also: {}", d.entity.aliases.join(", ")))
                .small()
                .color(WEAK),
        );
    }

    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            if let Some(s) = &d.entity.summary {
                ui.add_space(4.0);
                ui.label(RichText::new(s).color(STRONG));
            }
            if d.is_npc() {
                ui.add_space(8.0);
                where_changed = where_now_panel(ui, where_now, where_result);
            }
            if !d.ext_rows.is_empty() {
                ui.add_space(8.0);
                egui::Grid::new("ext")
                    .num_columns(2)
                    .spacing([12.0, 3.0])
                    .show(ui, |ui| {
                        for (k, v) in &d.ext_rows {
                            ui.label(RichText::new(k).color(WEAK));
                            ui.add(egui::Label::new(RichText::new(v).color(STRONG)).wrap());
                            ui.end_row();
                        }
                    });
            }
            for g in &d.relations {
                ui.add_space(8.0);
                ui.label(
                    RichText::new(format!("{} ({})", g.label, g.items.len()))
                        .strong()
                        .color(ACCENT),
                );
                for item in &g.items {
                    ui.horizontal_wrapped(|ui| {
                        let r = &item.view;
                        let link = ui.add(
                            egui::Label::new(
                                RichText::new(&r.other_name).color(STRONG).underline(),
                            )
                            .sense(Sense::click()),
                        );
                        if link.clicked() {
                            open = Some(r.other_id.clone());
                        }
                        ui.label(
                            RichText::new(state::kind_badge(r.other_kind))
                                .small()
                                .color(kind_color(r.other_kind)),
                        );
                        if let Some(t) = &item.data_text {
                            ui.label(RichText::new(t).small().color(WEAK));
                        }
                    });
                }
            }
            if let Some(e) = &d.relations_error {
                ui.label(RichText::new(e).color(WARN));
            }
            ui.add_space(10.0);
            ui.separator();
            let p = &d.entity.provenance;
            ui.label(
                RichText::new(format!(
                    "Source: {} · {} · confidence {:.0}%",
                    p.source_type.as_str(),
                    p.retrieved_at,
                    p.confidence * 100.0
                ))
                .small()
                .color(WEAK),
            );
            ui.add(egui::Label::new(RichText::new(&p.source_url).small().color(WEAK)).wrap());
            if unreviewed {
                ui.label(
                    RichText::new(
                        "Unreviewed data: generated automatically, may contain mistakes.",
                    )
                    .small()
                    .color(WARN),
                );
            }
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

/// Returns whether any input changed.
fn where_now_panel(
    ui: &mut egui::Ui,
    w: &mut state::WhereNowInputs,
    result: &WhereNowResult,
) -> bool {
    let mut changed = false;
    egui::Frame::new()
        .fill(Color32::from_rgba_premultiplied(30, 34, 44, 240))
        .corner_radius(CornerRadius::same(6))
        .inner_margin(Margin::same(8))
        .show(ui, |ui| {
            ui.label(RichText::new("Where now?").strong().color(ACCENT));
            ui.horizontal_wrapped(|ui| {
                egui::ComboBox::from_id_salt("season")
                    .width(80.0)
                    .selected_text(w.season.as_str())
                    .show_ui(ui, |ui| {
                        for s in Season::ALL {
                            changed |= ui.selectable_value(&mut w.season, s, s.as_str()).changed();
                        }
                    });
                ui.label("day");
                changed |= ui
                    .add(egui::TextEdit::singleline(&mut w.day).desired_width(28.0))
                    .changed();
                ui.label("time");
                changed |= ui
                    .add(egui::TextEdit::singleline(&mut w.time).desired_width(64.0))
                    .changed();
                egui::ComboBox::from_id_salt("weather")
                    .width(70.0)
                    .selected_text(w.weather.as_str())
                    .show_ui(ui, |ui| {
                        for x in Weather::ALL {
                            changed |= ui.selectable_value(&mut w.weather, x, x.as_str()).changed();
                        }
                    });
                ui.label("hearts");
                changed |= ui
                    .add(
                        egui::TextEdit::singleline(&mut w.hearts)
                            .desired_width(28.0)
                            .hint_text("0"),
                    )
                    .changed();
            });
            match result {
                WhereNowResult::Pending => {}
                WhereNowResult::Unknown => {
                    ui.label(RichText::new("No schedule rule matches.").color(WEAK));
                }
                WhereNowResult::Error(e) => {
                    ui.label(RichText::new(e).color(WARN));
                }
                WhereNowResult::Found(r) => {
                    let mut place = r.location_name.clone();
                    if let (Some(x), Some(y)) = (r.x, r.y) {
                        place.push_str(&format!(" ({x}, {y})"));
                    }
                    ui.label(RichText::new(place).size(16.0).color(STRONG));
                    let span = match (r.since, r.until) {
                        (Some(a), Some(b)) => format!(
                            "since {} until {}",
                            state::format_time(a),
                            state::format_time(b)
                        ),
                        (Some(a), None) => format!("since {}", state::format_time(a)),
                        (None, Some(b)) => format!("at home until {}", state::format_time(b)),
                        (None, None) => String::new(),
                    };
                    if !span.is_empty() {
                        ui.label(RichText::new(span).color(WEAK));
                    }
                    if let Some(n) = &r.note {
                        ui.label(RichText::new(n).color(WEAK));
                    }
                    let mut rule = format!("Rule: {} (priority {})", r.rule_label, r.rule_priority);
                    if let Some(f) = &r.festival {
                        rule.push_str(&format!(" · festival {f}"));
                    }
                    ui.label(RichText::new(rule).small().color(WEAK));
                    ui.label(
                        RichText::new(format!(
                            "{} · confidence {:.0}%",
                            r.source_type.as_str(),
                            r.confidence * 100.0
                        ))
                        .small()
                        .color(WEAK),
                    );
                }
            }
        });
    changed
}
