//! The eframe `App`: glue between eframe, the pure state and the drawing code.

use crate::backend::Backend;
use crate::handoff::{BarShape, Header, Session};
use crate::hotkey::SharedFold;
use crate::measure::{Cmd, Measure};
use crate::state::{self, Action, AppState, Fold};
use crate::ui;
use crate::ui_link::UiLink;
use eframe::egui::{self, Pos2, Rect, Vec2, ViewportCommand};

/// Unfolded window size in points (the user can resize it; folding keeps the width).
pub const WINDOW_SIZE: [f32; 2] = [520.0, 640.0];
/// Smallest unfolded size.
pub const MIN_UNFOLDED: [f32; 2] = [360.0, 240.0];
/// Height of the folded bar; the same bar heads the unfolded panel.
pub const BAR_HEIGHT: f32 = 44.0;
const EDGE_MARGIN: f32 = 16.0;

/// One discovered game pack.
#[derive(Debug, Clone, PartialEq)]
pub struct Game {
    pub name: String,
    pub accent: [u8; 3],
    pub path: std::path::PathBuf,
}

impl Game {
    /// Name from the pack's own meta, else the folder name.
    pub fn at(path: std::path::PathBuf) -> Game {
        let pack = oa_core::Pack::open(&path).ok();
        let meta = |k| pack.as_ref().and_then(|p| p.meta(k).ok().flatten());
        let name = meta("game_name")
            .or_else(|| {
                path.parent()
                    .and_then(|d| d.file_name())
                    .map(|n| n.to_string_lossy().replace('_', " "))
            })
            .unwrap_or_else(|| path.display().to_string());
        let id = meta("game").unwrap_or_else(|| name.clone());
        let accent = state::accent_rgb(&id, meta("accent").as_deref());
        Game { name, accent, path }
    }
}

pub fn open_pack(path: &std::path::Path) -> Result<Box<dyn Backend>, String> {
    if !path.exists() {
        return Err(format!("No pack file at {}", path.display()));
    }
    oa_core::Pack::open(path)
        .map(|p| Box::new(p) as Box<dyn Backend>)
        .map_err(|e| format!("Could not open pack {}: {e}", path.display()))
}

pub struct OverlayApp {
    state: AppState,
    /// Every game pack found at startup (one entry with `--pack`).
    games: Vec<Game>,
    game_chips: Vec<(String, [u8; 3])>,
    /// Index in `games` of the open game.
    game: usize,
    backend: Option<Box<dyn Backend>>,
    /// Friendly message shown when the pack could not be opened.
    missing: Option<String>,
    vis: SharedFold,
    first_pass: bool,
    /// Fold state last applied to the window (None until the first pass).
    applied: Option<bool>,
    /// Size to restore on unfold (remembers user resizes).
    unfolded_size: Vec2,
    focus: focus::Restore,
    pub measure: Option<Measure>,
    /// Link to the resident process, when this is its UI process.
    pub link: Option<UiLink>,
    /// Where to open instead of the top-right corner (a resumed session), in points.
    position: Option<[f32; 2]>,
    /// Global hotkey registration; dropping it unregisters the hotkey.
    pub hotkey: Option<crate::hotkey::Hotkey>,
}

impl OverlayApp {
    /// One game opens directly; several start on the "Choose a game" screen.
    pub fn new(games: Vec<Game>, vis: SharedFold) -> Self {
        let mut app = Self {
            state: AppState::new(vis.get()),
            game_chips: games.iter().map(|g| (g.name.clone(), g.accent)).collect(),
            games,
            game: 0,
            backend: None,
            missing: None,
            vis,
            first_pass: true,
            applied: None,
            unfolded_size: WINDOW_SIZE.into(),
            focus: Default::default(),
            measure: None,
            link: None,
            position: None,
            hotkey: None,
        };
        match app.games.len() {
            0 => app.missing = Some("No game packs found".into()),
            1 => app.pick(0),
            _ => app.state.picking = true,
        }
        app
    }

    /// Reopen a session the resident kept while the UI was unloaded.
    pub fn resume(&mut self, s: Session) {
        self.unfolded_size = s.size.into();
        self.position = Some(s.pos);
        self.focus.remember(); // our window is not up yet: this is the game
        let game = |g: &Game| Some(&g.path) == s.pack.as_ref();
        if let Some(i) = self.games.iter().position(game) {
            if self.games.len() > 1 {
                self.pick(i);
            }
            if let Some(b) = &self.backend {
                self.state
                    .resume(s.query, s.selected, &s.cards, s.where_now, b.as_ref());
            }
        }
        self.state.picking = s.picking;
        self.state.game_sel = s.game_sel;
    }

    /// The session and the folded bar's geometry, or `None` while the bar is
    /// not at rest (still resizing, or under the pointer and so highlighted).
    fn handoff(&self, ctx: &egui::Context, toggles: u32) -> Option<Header> {
        let (rect, scale, pointer) = ctx.input(|i| {
            let scale = i.viewport().native_pixels_per_point.unwrap_or(1.0);
            (i.viewport().inner_rect, scale, i.pointer.latest_pos())
        });
        let rect = rect.filter(|r| (r.height() - BAR_HEIGHT).abs() < 1.0)?;
        if pointer.is_some_and(|p| Rect::from_min_size(Pos2::ZERO, rect.size()).contains(p)) {
            return None;
        }
        let px = |v: f32| (v * scale).round() as i32;
        let st = &self.state;
        let band = if st.pack_label.is_some() {
            BAR_HEIGHT
        } else {
            0.0
        };
        Some(Header {
            toggles,
            session: Session {
                pack: self
                    .backend
                    .is_some()
                    .then(|| self.games.get(self.game).map(|g| g.path.clone()))
                    .flatten(),
                picking: st.picking,
                game_sel: st.game_sel,
                query: st.query.clone(),
                selected: st.selected,
                cards: st.open_cards(),
                where_now: st.where_now.clone(),
                size: self.unfolded_size.into(),
                pos: rect.min.into(),
            },
            bar: BarShape {
                x: px(rect.min.x),
                y: px(rect.min.y),
                w: px(rect.width()) as u32,
                h: px(rect.height()) as u32,
                close_from: px(rect.width() - ui::CLOSE_ZONE) as u32,
                band: px(band) as u32,
                scale,
            },
        })
    }

    /// Switch to game `i`: fresh search and cards, same fold state.
    fn pick(&mut self, i: usize) {
        let Some(game) = self.games.get(i) else {
            return;
        };
        self.state = AppState::new(self.state.fold.is_unfolded());
        self.state.game_sel = i;
        self.game = i;
        self.state.focus_search = true;
        match open_pack(&game.path) {
            Ok(b) => {
                self.state.load_meta(b.as_ref());
                self.backend = Some(b);
                self.missing = None;
            }
            Err(msg) => {
                eprintln!("overlay-anything: {msg}");
                self.backend = None;
                self.missing = Some(msg);
            }
        }
    }

    /// Fold or unfold from the UI thread (button, Esc, local shortcut, `--measure`).
    fn set_unfolded(&mut self, ctx: &egui::Context, unfolded: bool) {
        self.vis.set(unfolded);
        self.state.set_fold(Fold::from_bool(unfolded));
        ctx.request_repaint(); // draw the new layout
    }

    /// Resize the window to match the fold state, once per change.
    fn sync_window(&mut self, ctx: &egui::Context) {
        let unfolded = self.state.fold.is_unfolded();
        if self.applied == Some(unfolded) {
            return;
        }
        let first = self.applied.is_none();
        self.applied = Some(unfolded);
        let current = ctx.input(|i| i.viewport().inner_rect).map(|r| r.size());
        if unfolded {
            ctx.send_viewport_cmd(ViewportCommand::InnerSize(self.unfolded_size));
            ctx.send_viewport_cmd(ViewportCommand::MinInnerSize(MIN_UNFOLDED.into()));
            ctx.send_viewport_cmd(ViewportCommand::Resizable(true));
            if first && self.position.is_some() {
                ctx.send_viewport_cmd(ViewportCommand::Focus);
            } else if !first {
                // Before taking focus: remember who had it (normally the game).
                self.focus.remember();
                ctx.send_viewport_cmd(ViewportCommand::Focus);
            }
        } else {
            if let (false, Some(size)) = (first, current) {
                self.unfolded_size = size;
            }
            let width = current.map_or(WINDOW_SIZE[0], |s| s.x);
            ctx.send_viewport_cmd(ViewportCommand::Resizable(false));
            ctx.send_viewport_cmd(ViewportCommand::MinInnerSize(Vec2::new(
                MIN_UNFOLDED[0],
                BAR_HEIGHT,
            )));
            ctx.send_viewport_cmd(ViewportCommand::InnerSize(Vec2::new(width, BAR_HEIGHT)));
            if !first {
                self.focus.restore();
            }
        }
    }
}

/// Tune egui for a small, quiet overlay. Called once at startup.
pub fn configure_context(ctx: &egui::Context) {
    ctx.set_fonts(fonts());
    ctx.set_visuals(visuals());
    ctx.all_styles_mut(|s| {
        s.spacing.item_spacing = Vec2::new(8.0, 6.0);
        s.spacing.button_padding = Vec2::new(10.0, 4.0);
        // A solid scroll bar takes its own column, so it never covers right-aligned values.
        s.spacing.scroll = egui::style::ScrollStyle::solid();
        s.spacing.scroll.bar_outer_margin = 6.0;
        s.spacing.interact_size.y = 28.0;
        s.text_styles
            .insert(egui::TextStyle::Body, egui::FontId::proportional(14.5));
        s.text_styles
            .insert(egui::TextStyle::Button, egui::FontId::proportional(14.5));
        s.text_styles
            .insert(egui::TextStyle::Small, egui::FontId::proportional(12.5));
        // A blinking cursor would repaint twice a second while idle.
        s.visuals.text_cursor.blink = false;
        // No fades: every animation frame is a repaint.
        s.animation_time = 0.0;
        s.scroll_animation = egui::style::ScrollAnimation::none();
        s.visuals.window_shadow = egui::epaint::Shadow::NONE;
        s.visuals.popup_shadow = egui::epaint::Shadow::NONE;
    });
}

/// Atkinson Hyperlegible (regular + bold) first, egui's default fonts as fallback.
fn fonts() -> egui::FontDefinitions {
    use egui::{FontData, FontFamily};
    use std::sync::Arc;
    let mut f = egui::FontDefinitions::default();
    f.font_data.insert(
        "atkinson".into(),
        Arc::new(FontData::from_static(include_bytes!(
            "../assets/fonts/AtkinsonHyperlegible-Regular.ttf"
        ))),
    );
    f.font_data.insert(
        "atkinson-bold".into(),
        Arc::new(FontData::from_static(include_bytes!(
            "../assets/fonts/AtkinsonHyperlegible-Bold.ttf"
        ))),
    );
    let fallback = f.families[&FontFamily::Proportional].clone();
    let with = |first: &str| std::iter::once(first.to_owned()).chain(fallback.iter().cloned());
    f.families
        .insert(FontFamily::Proportional, with("atkinson").collect());
    f.families.insert(
        FontFamily::Name(ui::BOLD.into()),
        with("atkinson-bold").collect(),
    );
    f
}

/// Light "index card" visuals: cream paper, warm ink, blue focus.
fn visuals() -> egui::Visuals {
    use egui::{CornerRadius, Stroke};
    let mut v = egui::Visuals::light();
    v.panel_fill = ui::PAGE;
    v.window_fill = ui::PAGE;
    v.extreme_bg_color = egui::Color32::WHITE; // text inputs sit a step brighter than the page
    v.faint_bg_color = ui::HOVER;
    v.hyperlink_color = ui::INK;
    v.window_stroke = Stroke::new(1.0, ui::INK);
    v.window_corner_radius = CornerRadius::ZERO;
    v.menu_corner_radius = CornerRadius::ZERO;
    v.selection.bg_fill = ui::RULE;
    v.selection.stroke = Stroke::new(2.0, ui::INK);
    v.text_cursor.stroke = Stroke::new(2.0, ui::INK);
    let w = &mut v.widgets;
    w.noninteractive.fg_stroke = Stroke::new(1.0, ui::INK);
    w.noninteractive.bg_stroke = Stroke::new(1.0, ui::RULE);
    w.noninteractive.corner_radius = CornerRadius::ZERO;
    for (st, bg, border) in [
        (&mut w.inactive, ui::PAGE, 1.5),
        (&mut w.hovered, ui::HOVER, 2.0),
        (&mut w.active, ui::HOVER, 2.0),
        (&mut w.open, ui::HOVER, 2.0),
    ] {
        st.bg_fill = bg;
        st.weak_bg_fill = bg;
        st.bg_stroke = Stroke::new(border, ui::INK);
        st.fg_stroke = Stroke::new(1.0, ui::INK);
        st.corner_radius = CornerRadius::ZERO;
        st.expansion = 0.0;
    }
    v
}

impl eframe::App for OverlayApp {
    /// Runs before every pass.
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if let Some(l) = self.link.as_mut() {
            l.on_logic();
        }
        // The hotkey thread may have flipped the flag; bring the UI state in line
        // (`ui()` then resizes the window).
        let want = Fold::from_bool(self.vis.get());
        if want != self.state.fold {
            self.state.set_fold(want);
            if self.measure.is_some() {
                println!("fold={want:?}");
            }
        }
        let cmds = match self.measure.as_mut() {
            Some(m) => m.on_logic(ctx),
            None => return,
        };
        for c in cmds {
            match c {
                Cmd::Query(q) => {
                    self.state.query = q;
                    if let Some(b) = &self.backend {
                        self.state.sync_query(b.as_ref());
                    }
                }
                Cmd::Key(k) => {
                    if let Some(b) = &self.backend {
                        if self.state.handle_key(k, b.as_ref()) == Action::Fold {
                            self.set_unfolded(ctx, false);
                        }
                    }
                }
                Cmd::Back => self.state.back(),
                Cmd::Exit => {
                    let m = self.measure.as_ref().map(Measure::ui_passes).unwrap_or(0);
                    println!("ui_passes={m} searches={}", self.state.searches_run);
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
            }
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        if std::mem::take(&mut self.first_pass) {
            if self.measure.is_some() {
                println!("renderer={}", renderer_info(frame));
            }
            if let Some(pos) = self.position {
                ctx.send_viewport_cmd(ViewportCommand::OuterPosition(pos.into()));
            } else if let Some(mon) = ctx.input(|i| i.viewport().monitor_size) {
                let pos = state::top_right_position([mon.x, mon.y], WINDOW_SIZE, EDGE_MARGIN);
                ctx.send_viewport_cmd(ViewportCommand::OuterPosition(pos.into()));
            }
        }
        let action = ui::draw(
            ui,
            &mut self.state,
            self.backend.as_deref(),
            self.missing.as_deref(),
            &self.game_chips,
        );
        match action {
            Action::None => {}
            Action::ChooseGame => self.state.picking = true,
            Action::PickGame(i) => {
                self.pick(i);
                ctx.request_repaint();
            }
            Action::Fold => self.set_unfolded(&ctx, false),
            Action::Unfold => self.set_unfolded(&ctx, true),
        }
        self.sync_window(&ctx);
        if let Some(m) = self.measure.as_mut() {
            m.on_ui(&ctx);
        }
        if let Some(mut l) = self.link.take() {
            let folded = !self.state.fold.is_unfolded();
            l.on_ui(&ctx, &self.vis, folded, |seen| self.handoff(&ctx, seen));
            self.link = Some(l);
        }
    }

    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        [0.0, 0.0, 0.0, 0.0] // transparent window; the panel draws its own background
    }

    fn persist_egui_memory(&self) -> bool {
        false
    }

    fn raw_input_hook(&mut self, _ctx: &egui::Context, raw: &mut egui::RawInput) {
        // egui makes its font atlas as wide as the GPU's max texture side
        // (often 16384 px). Cap it: a narrow atlas is a smaller CPU+GPU buffer.
        if let Some(side) = raw.max_texture_side.as_mut() {
            *side = (*side).min(2048);
        }
    }
}

/// Which GPU/driver eframe ended up using (printed in `--measure`/trace runs).
fn renderer_info(frame: &eframe::Frame) -> String {
    #[cfg(feature = "glow")]
    if let Some(gl) = frame.gl() {
        use eframe::glow::HasContext as _;
        // SAFETY: plain glGetString calls on the current context, on the UI thread.
        let (renderer, version) = unsafe {
            (
                gl.get_parameter_string(eframe::glow::RENDERER),
                gl.get_parameter_string(eframe::glow::VERSION),
            )
        };
        return format!("glow: {renderer} / {version}");
    }
    #[cfg(feature = "wgpu")]
    if let Some(rs) = frame.wgpu_render_state() {
        let i = rs.adapter.get_info();
        return format!(
            "wgpu: {} ({:?}, {:?}, driver {} {})",
            i.name, i.backend, i.device_type, i.driver, i.driver_info
        );
    }
    let _ = frame;
    "unknown".into()
}

/// Folding no longer hides the window, so Windows would leave keyboard focus on
/// the overlay. Hand it back to the window that had it before we unfolded
/// (normally the game).
#[cfg(windows)]
mod focus {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::GetActiveWindow;
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, SetForegroundWindow};

    #[derive(Default)]
    pub struct Restore(isize);

    impl Restore {
        pub fn remember(&mut self) {
            // SAFETY: no arguments; returns a window handle or 0.
            self.0 = unsafe { GetForegroundWindow() };
        }
        pub fn restore(&mut self) {
            let prev = std::mem::take(&mut self.0);
            // Only while we are the active window: never take focus from a third app.
            // SAFETY: plain Win32 calls on the UI thread; a stale handle just fails.
            unsafe {
                if prev != 0 && GetActiveWindow() != 0 {
                    SetForegroundWindow(prev);
                }
            }
        }
    }
}

#[cfg(not(windows))]
mod focus {
    #[derive(Default)]
    pub struct Restore;

    impl Restore {
        pub fn remember(&mut self) {}
        pub fn restore(&mut self) {}
    }
}
