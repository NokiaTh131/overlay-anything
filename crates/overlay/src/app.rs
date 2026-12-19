//! The eframe `App`: glue between eframe, the pure state and the drawing code.

use crate::backend::Backend;
use crate::hotkey::{apply_visibility, SharedVisibility};
use crate::measure::{Cmd, Measure};
use crate::state::{self, Action, AppState, Visibility};
use crate::ui;
use eframe::egui;

/// Window size in points.
pub const WINDOW_SIZE: [f32; 2] = [520.0, 640.0];
const EDGE_MARGIN: f32 = 16.0;

pub struct OverlayApp {
    state: AppState,
    backend: Option<Box<dyn Backend>>,
    /// Friendly message shown when the pack could not be opened.
    missing: Option<String>,
    vis: SharedVisibility,
    first_pass: bool,
    pub measure: Option<Measure>,
    /// Global hotkey registration; dropping it unregisters the hotkey.
    pub hotkey: Option<crate::hotkey::Hotkey>,
}

impl OverlayApp {
    pub fn new(backend: Result<Box<dyn Backend>, String>, vis: SharedVisibility) -> Self {
        let mut state = AppState::new(vis.get());
        let (backend, missing) = match backend {
            Ok(b) => {
                state.load_meta(b.as_ref());
                (Some(b), None)
            }
            Err(msg) => (None, Some(msg)),
        };
        Self {
            state,
            backend,
            missing,
            vis,
            first_pass: true,
            measure: None,
            hotkey: None,
        }
    }

    fn hide(&mut self, ctx: &egui::Context) {
        if self.vis.set(false) {
            apply_visibility(ctx, &self.vis, false);
        }
        self.state.set_visibility(Visibility::Hidden);
    }
}

/// Tune egui for a small, quiet overlay. Called once at startup.
pub fn configure_context(ctx: &egui::Context) {
    ctx.set_visuals(egui::Visuals::dark());
    ctx.all_styles_mut(|s| {
        // A blinking cursor would repaint twice a second while idle.
        s.visuals.text_cursor.blink = false;
        // No fades: every animation frame is a repaint.
        s.animation_time = 0.0;
        s.scroll_animation = egui::style::ScrollAnimation::none();
        s.visuals.window_shadow = egui::epaint::Shadow::NONE;
        s.visuals.popup_shadow = egui::epaint::Shadow::NONE;
    });
}

impl eframe::App for OverlayApp {
    /// Runs before every pass, and also while the window is hidden whenever
    /// someone calls `request_repaint` (eframe 0.38 runs a logic-only pass then).
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        // The hotkey thread may have flipped visibility (and already sent the
        // viewport command); bring the UI state in line.
        let want = Visibility::from_bool(self.vis.get());
        if want != self.state.visibility {
            self.state.set_visibility(want);
            if self.measure.is_some() {
                println!("visibility={want:?}");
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
                        if self.state.handle_key(k, b.as_ref()) == Action::Hide {
                            self.hide(ctx);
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
        let first = std::mem::take(&mut self.first_pass);
        if first {
            if self.measure.is_some() {
                println!("renderer={}", renderer_info(frame));
            }
            // Let other threads map/unmap the window without waiting for eframe's
            // 100 ms repaint throttle on invisible windows (see hotkey::apply_visibility).
            // Weak: eframe must stay the owner, or closing the window would hang.
            if let Some(w) = frame.winit_window().map(std::sync::Arc::downgrade) {
                self.vis.set_direct(Box::new(move |v| {
                    if let Some(w) = w.upgrade() {
                        w.set_visible(v);
                        if v {
                            w.focus_window();
                        }
                    }
                }));
            }
            if let Some(mon) = ctx.input(|i| i.viewport().monitor_size) {
                let pos = state::top_right_position([mon.x, mon.y], WINDOW_SIZE, EDGE_MARGIN);
                ctx.send_viewport_cmd(egui::ViewportCommand::OuterPosition(pos.into()));
            }
            if !self.state.visibility.is_visible() {
                // eframe maps the window after the first paint; unmap it again
                // (the command is processed right after that, in the same frame).
                apply_visibility(&ctx, &self.vis, false);
            }
        }
        // Hidden: draw nothing and request nothing, so the loop goes back to sleep.
        if !self.state.visibility.is_visible() {
            if let (true, Some(m)) = (first, self.measure.as_mut()) {
                m.on_ui(&ctx);
            }
            return;
        }
        let action = ui::draw(
            ui,
            &mut self.state,
            self.backend.as_deref(),
            self.missing.as_deref(),
        );
        if action == Action::Hide {
            self.hide(&ctx);
        }
        if let Some(m) = self.measure.as_mut() {
            m.on_ui(&ctx);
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
