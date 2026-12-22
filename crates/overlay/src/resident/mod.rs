//! The resident process: what stays in memory while you play.
//!
//! An OpenGL context keeps its driver loaded for as long as it exists, which is
//! most of the overlay's memory. So the UI runs in a process of its own that
//! exits after the overlay has been folded for a while. This process outlives
//! it. It owns the global hotkey, shows the last picture of the folded bar in a
//! plain window (no egui, no OpenGL, no pack), and starts the UI again on
//! unfold, handing back the session it was given.

#[cfg(target_os = "linux")]
#[path = "x11.rs"]
mod platform;
#[cfg(windows)]
#[path = "win32.rs"]
mod platform;

use crate::handoff::{self, Bar, FromUi, Header, Session, RELEASE, TOGGLE};
use platform::{Shell, Waker};
use std::io::{BufReader, Write};
use std::process::{ChildStdin, Command, Stdio};
use std::time::Instant;

/// Pointer travel, in physical pixels, that turns a click into a drag.
const DRAG_THRESHOLD: i32 = 4;

/// Things that happen to the resident.
#[derive(Debug, PartialEq)]
pub enum Event {
    Hotkey,
    /// The bar was clicked.
    Unfold,
    /// The bar's close button was clicked.
    Close,
    /// A message from UI process number `.0`.
    Ui(u32, FromUi),
    /// UI process number `.0` ended with exit code `.1`.
    Exited(u32, i32),
}

/// What to do about them.
#[derive(Debug, PartialEq)]
enum Effect {
    StartUi(Option<Box<Session>>),
    SendToggle,
    /// Show the bar, then let the UI process go.
    TakeOver(Bar),
    HideBar,
    Quit(i32),
}

struct Ui {
    id: u32,
    toggles_sent: u32,
}

/// The decisions, free of windows and processes.
#[derive(Default)]
struct Machine {
    last_id: u32,
    /// The running UI process; `None` while only the bar is up.
    ui: Option<Ui>,
    session: Option<Box<Session>>,
    /// Toggles sent to the UI that was unloaded last.
    last_toggles: u32,
}

impl Machine {
    fn start(&mut self) -> Vec<Effect> {
        self.last_id += 1;
        self.ui = Some(Ui {
            id: self.last_id,
            toggles_sent: 0,
        });
        vec![Effect::StartUi(self.session.clone())]
    }

    /// The bar could not be shown: keep the UI that offered it.
    fn undo_take_over(&mut self) {
        self.ui = Some(Ui {
            id: self.last_id,
            toggles_sent: self.last_toggles,
        });
    }

    fn is_current(&self, id: u32) -> bool {
        self.ui.as_ref().is_some_and(|u| u.id == id)
    }

    /// `bar_at`: where the bar is now, in points, if it is showing.
    fn on(&mut self, ev: Event, bar_at: Option<[f32; 2]>) -> Vec<Effect> {
        match ev {
            Event::Hotkey | Event::Unfold if self.ui.is_none() => {
                if let (Some(s), Some(pos)) = (self.session.as_mut(), bar_at) {
                    s.pos = pos;
                }
                self.start()
            }
            Event::Hotkey => {
                if let Some(u) = &mut self.ui {
                    u.toggles_sent += 1;
                }
                vec![Effect::SendToggle]
            }
            // Second click of a double click: the UI is already on its way.
            Event::Unfold => vec![],
            Event::Close => vec![Effect::Quit(0)],
            Event::Ui(id, FromUi::Ready) if self.is_current(id) => vec![Effect::HideBar],
            Event::Ui(id, FromUi::Handoff(h, rgba)) if self.is_current(id) => {
                // A toggle crossed the handoff on the way: the user is unfolding.
                if self
                    .ui
                    .as_ref()
                    .is_some_and(|u| u.toggles_sent != h.toggles)
                {
                    return vec![];
                }
                let Header {
                    toggles,
                    session,
                    bar,
                } = *h;
                self.ui = None;
                self.last_toggles = toggles;
                self.session = Some(Box::new(session));
                vec![Effect::TakeOver(Bar { shape: bar, rgba })]
            }
            Event::Ui(..) => vec![],
            // The UI ended without a handoff: the user closed it, or it failed.
            Event::Exited(id, code) if self.is_current(id) => vec![Effect::Quit(code)],
            Event::Exited(..) => vec![],
        }
    }
}

/// Run until the user closes the overlay; returns the exit code. `Err` means
/// this desktop can't host the bar, so the caller should run in one process.
pub fn run(hotkey: bool) -> Result<i32, String> {
    let mut shell = Shell::new(hotkey)?;
    let trace = std::env::var_os("OA_TRACE").is_some_and(|v| v != "0");
    let mut m = Machine::default();
    let mut to_ui: Option<ChildStdin> = None;
    let mut started = Instant::now();
    let mut effects = m.start();
    loop {
        for e in effects {
            match e {
                Effect::StartUi(session) => {
                    started = Instant::now();
                    match start_ui(m.last_id, session.as_deref(), shell.waker()) {
                        Ok(stdin) => to_ui = Some(stdin),
                        Err(e) => {
                            eprintln!("overlay-anything: could not start the window: {e}");
                            return Ok(1);
                        }
                    }
                }
                Effect::SendToggle => send(&mut to_ui, TOGGLE),
                Effect::TakeOver(bar) => {
                    if let Err(e) = shell.show(bar) {
                        // The UI stays, folded and fully working.
                        eprintln!("overlay-anything: could not show the bar: {e}");
                        m.undo_take_over();
                        continue;
                    }
                    send(&mut to_ui, RELEASE);
                    to_ui = None;
                    if trace {
                        println!("ui=unloaded");
                    }
                }
                Effect::HideBar => {
                    shell.hide();
                    if trace {
                        let ms = started.elapsed().as_secs_f64() * 1000.0;
                        println!("ui=ready ms={ms:.1}");
                    }
                }
                // Dropping `to_ui` on return makes a UI that is still starting exit.
                Effect::Quit(code) => return Ok(code),
            }
        }
        let ev = shell.next_event()?;
        effects = m.on(ev, shell.bar_position());
    }
}

fn send(to_ui: &mut Option<ChildStdin>, msg: &str) {
    if let Some(w) = to_ui {
        // An error means the UI is ending; its `Exited` event follows.
        let _ = writeln!(w, "{msg}").and_then(|()| w.flush());
    }
}

/// Start this program again as the UI process, with the same arguments.
fn start_ui(id: u32, session: Option<&Session>, waker: Waker) -> Result<ChildStdin, String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let mut child = Command::new(exe)
        .args(std::env::args_os().skip(1))
        .arg(crate::args::UI_PROCESS)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .map_err(|e| e.to_string())?;
    platform::allow_focus(child.id());
    let (Some(mut stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
        return Err("no pipes".into());
    };
    let json = serde_json::to_string(&session).map_err(|e| e.to_string())?;
    // A failed write means the UI already ended; the thread below reports it.
    let _ = writeln!(stdin, "{json}").and_then(|()| stdin.flush());
    crate::hotkey::spawn("oa-ui-reader", move || {
        let mut r = BufReader::new(stdout);
        while let Ok(Some(msg)) = handoff::read_from_ui(&mut r) {
            waker.send(Event::Ui(id, msg));
        }
        drop(r);
        let code = child.wait().ok().and_then(|s| s.code()).unwrap_or(1);
        waker.send(Event::Exited(id, code));
    });
    Ok(stdin)
}

/// The bar's pixels while hovered: its ink lightens, as in `ui::bar`.
fn hovered(bar: &Bar) -> Vec<u8> {
    let from = f32::from(crate::ui::BAR.r());
    let to = f32::from(crate::ui::BAR_HOVER.r());
    let lift = |c: u8| {
        let t = (f32::from(c) - from).max(0.0) / (255.0 - from);
        (to + t * (255.0 - to)).round() as u8
    };
    let mut out = bar.rgba.clone();
    for row in out.chunks_exact_mut(bar.shape.w as usize * 4) {
        for px in row
            .as_chunks_mut::<4>()
            .0
            .iter_mut()
            .skip(bar.shape.band as usize)
        {
            px[..3].iter_mut().for_each(|c| *c = lift(*c));
        }
    }
    out
}

/// Turns button and motion events into a click or a drag. Shared by both platforms.
#[derive(Default)]
struct Press {
    /// Pointer and bar positions (screen coordinates) when the button went down.
    down: Option<([i32; 2], [i32; 2])>,
    dragging: bool,
}

impl Press {
    fn press(&mut self, pointer: [i32; 2], bar: [i32; 2]) {
        self.down = Some((pointer, bar));
        self.dragging = false;
    }
    /// Where the bar should move to, if it is being dragged.
    fn motion(&mut self, p: [i32; 2]) -> Option<[i32; 2]> {
        let (from, bar) = self.down?;
        let d = [p[0] - from[0], p[1] - from[1]];
        self.dragging |= d[0].abs().max(d[1].abs()) > DRAG_THRESHOLD;
        self.dragging.then(|| [bar[0] + d[0], bar[1] + d[1]])
    }
    /// `x`: pointer position inside the bar.
    fn release(&mut self, x: i32, close_from: u32) -> Option<Event> {
        self.down.take()?;
        if std::mem::take(&mut self.dragging) {
            None
        } else if x >= close_from as i32 {
            Some(Event::Close)
        } else {
            Some(Event::Unfold)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::handoff::sample;

    fn offer(id: u32, toggles: u32) -> Event {
        let h = sample::header(toggles);
        Event::Ui(id, FromUi::Handoff(Box::new(h), sample::bar().rgba))
    }

    #[test]
    fn unload_then_resume_where_the_bar_was_left() {
        let mut m = Machine::default();
        assert_eq!(m.start(), vec![Effect::StartUi(None)]);
        assert_eq!(m.on(Event::Hotkey, None), vec![Effect::SendToggle]);
        assert_eq!(
            m.on(offer(1, 1), None),
            vec![Effect::TakeOver(sample::bar())]
        );
        assert_eq!(
            m.on(Event::Exited(1, 0), None),
            vec![],
            "released on purpose"
        );
        let mut want = sample::header(1).session;
        want.pos = [7.0, 9.0];
        assert_eq!(
            m.on(Event::Unfold, Some([7.0, 9.0])),
            vec![Effect::StartUi(Some(Box::new(want)))]
        );
        assert_eq!(m.on(Event::Unfold, None), vec![], "double click");
        assert_eq!(
            m.on(Event::Ui(2, FromUi::Ready), None),
            vec![Effect::HideBar]
        );
        assert_eq!(
            m.on(Event::Exited(2, 0), None),
            vec![Effect::Quit(0)],
            "closed"
        );
    }

    #[test]
    fn a_toggle_that_crosses_a_handoff_wins() {
        let mut m = Machine::default();
        m.start();
        m.on(Event::Hotkey, None); // fold
        m.on(Event::Hotkey, None); // unfold, sent before the handoff arrived
        assert_eq!(m.on(offer(1, 1), None), vec![]);
        assert!(m.ui.is_some(), "the UI stays");
        m.on(Event::Hotkey, None);
        assert_eq!(m.on(offer(1, 3), None).len(), 1, "a later handoff works");
    }

    #[test]
    fn stale_processes_are_ignored_and_failures_quit() {
        let mut m = Machine::default();
        m.start();
        m.on(offer(1, 0), None);
        m.on(Event::Hotkey, None);
        assert_eq!(m.on(Event::Ui(1, FromUi::Ready), None), vec![]);
        assert_eq!(m.on(Event::Exited(1, 0), None), vec![]);
        assert_eq!(m.on(Event::Exited(2, 1), None), vec![Effect::Quit(1)]);
    }

    #[test]
    fn click_or_drag() {
        let mut p = Press::default();
        assert_eq!(p.release(5, 80), None, "no press");
        p.press([100, 100], [90, 90]);
        assert_eq!(p.motion([102, 101]), None, "a shaky click");
        assert_eq!(p.release(12, 80), Some(Event::Unfold));
        p.press([100, 100], [20, 90]);
        assert_eq!(p.release(80, 80), Some(Event::Close));
        p.press([100, 100], [90, 90]);
        assert_eq!(p.motion([150, 80]), Some([140, 70]));
        assert_eq!(p.motion([100, 100]), Some([90, 90]), "back to the start");
        assert_eq!(p.release(12, 80), None, "a drag is not a click");
        assert_eq!(p.motion([0, 0]), None);
    }

    #[test]
    fn hover_lightens_ink_only() {
        let mut bar = sample::bar();
        bar.rgba[4 * 50..4 * 50 + 3].fill(0xff);
        let h = hovered(&bar);
        let px = |i: usize| &h[4 * i..4 * i + 4];
        assert_eq!(px(0), [0x1a, 0x1a, 0x1a, 0xff], "the band stays");
        assert_eq!(px(20), [0x36, 0x36, 0x36, 0xff]);
        assert_eq!(px(50), [0xff; 4], "white text stays white");
    }
}
