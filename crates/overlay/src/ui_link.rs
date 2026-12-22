//! The UI process's end of the link to the resident process (see `resident`).

use crate::handoff::{self, Header, Session, RELEASE, TOGGLE};
use crate::hotkey::{self, SharedFold};
use eframe::egui;
use std::io::BufRead;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Retry interval while something (the pointer, a resize) holds up a handoff.
const RETRY: Duration = Duration::from_secs(1);
/// After `release`, keep the window up while the resident's bar maps over it.
const OVERLAP: Duration = Duration::from_millis(100);

pub struct UiLink {
    grace: Duration,
    /// Toggles received from the resident so far.
    toggles: Arc<AtomicU32>,
    folded_at: Option<Instant>,
    /// Value of `toggles` when the bar was offered to the resident.
    offered: Option<u32>,
    drew: bool,
    ready_sent: bool,
}

/// First line from the resident: the session to resume, if any.
pub fn read_session() -> Option<Session> {
    let mut line = String::new();
    std::io::stdin().lock().read_line(&mut line).ok()?;
    serde_json::from_str(&line).ok().flatten()
}

impl UiLink {
    /// Start the thread that obeys the resident.
    pub fn start(ctx: egui::Context, vis: SharedFold, grace: Duration) -> Self {
        let toggles = Arc::new(AtomicU32::new(0));
        let seen = toggles.clone();
        hotkey::spawn("oa-link", move || {
            for line in std::io::stdin().lock().lines() {
                match line.as_deref() {
                    Ok(TOGGLE) => {
                        seen.fetch_add(1, Ordering::AcqRel);
                        hotkey::toggle_from_any_thread(&ctx, &vis);
                    }
                    Ok(RELEASE) => std::thread::sleep(OVERLAP),
                    _ => break,
                }
            }
            // Released, or the resident is gone.
            ctx.send_viewport_cmd_to(egui::ViewportId::ROOT, egui::ViewportCommand::Close);
            ctx.request_repaint_of(egui::ViewportId::ROOT);
            std::thread::sleep(Duration::from_secs(2));
            std::process::exit(0); // the window did not close by itself
        });
        Self {
            grace,
            toggles,
            folded_at: None,
            offered: None,
            drew: false,
            ready_sent: false,
        }
    }

    /// Call at the start of every pass: a pass after the first drawn one means
    /// the first frame is on screen, so the resident can drop its own bar.
    pub fn on_logic(&mut self) {
        if self.drew && !std::mem::replace(&mut self.ready_sent, true) {
            let _ = handoff::write_ready(&mut std::io::stdout().lock());
        } else if !self.drew {
            self.ready_sent = false;
        }
    }

    /// Call at the end of every drawn pass. Once the bar has been folded and
    /// left alone for the grace period, photograph it and offer it, with the
    /// session, to the resident. `header` is only called then.
    pub fn on_ui(
        &mut self,
        ctx: &egui::Context,
        vis: &SharedFold,
        folded: bool,
        header: impl FnOnce(u32) -> Option<Header>,
    ) {
        if !std::mem::replace(&mut self.drew, true) {
            ctx.request_repaint(); // so `on_logic` runs once more
        }
        if !folded {
            self.folded_at = None;
            self.offered = None;
            return;
        }
        let seen = self.toggles.load(Ordering::Acquire);
        if self.offered.is_some_and(|at| at == seen) {
            return;
        }
        self.offered = None;
        let waited = self.folded_at.get_or_insert_with(Instant::now).elapsed();
        if waited < self.grace {
            ctx.request_repaint_after(self.grace - waited);
            return;
        }
        let Some(mut header) = header(seen) else {
            ctx.request_repaint_after(RETRY);
            return;
        };
        self.offered = Some(seen);
        let vis = vis.clone();
        ctx.request_screenshot(move |img| {
            if vis.get() {
                return; // unfolded meanwhile
            }
            // The picture's own size is exact; the header's went through points.
            let [w, h] = img.resolution();
            (header.bar.w, header.bar.h) = (w as u32, h as u32);
            let rgba: Vec<u8> = img.pixels().iter().flat_map(|p| p.to_array()).collect();
            let _ = handoff::write_handoff(&mut std::io::stdout().lock(), &header, &rgba);
        });
    }
}
