//! Global hotkey (Ctrl+Shift+Space) and the cross-thread show/hide path.
//!
//! Wake-up path while hidden:
//!   OS hotkey -> global-hotkey's channel -> our helper thread (blocked in `recv()`)
//!   -> `SharedVisibility::toggle()` -> `send_viewport_cmd_to(ROOT, Visible(..))`
//!   -> `request_repaint()` (wakes winit's event loop through its proxy)
//!   -> eframe processes the command (in a full pass, or in the logic-only pass it
//!      runs for invisible windows) and maps/unmaps the window.
//!
//! Nothing here polls: the helper thread sleeps in `recv()` and the event loop
//! sleeps in `ControlFlow::Wait` until the next OS event.

use crate::state::Visibility;
use eframe::egui::{self, ViewportCommand, ViewportId};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};

/// Direct window show/hide, callable from any thread (wraps winit's `Window`,
/// which is `Send + Sync`; on Windows winit forwards the call to the UI thread).
pub type DirectShow = Box<dyn Fn(bool) + Send + Sync>;

/// The single source of truth for "should the window be shown", shared between
/// the UI thread and the hotkey thread.
#[derive(Clone)]
pub struct SharedVisibility {
    flag: Arc<AtomicBool>,
    direct: Arc<OnceLock<DirectShow>>,
}

impl std::fmt::Debug for SharedVisibility {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SharedVisibility")
            .field("visible", &self.get())
            .field("direct", &self.direct.get().is_some())
            .finish()
    }
}

impl SharedVisibility {
    pub fn new(visible: bool) -> Self {
        Self {
            flag: Arc::new(AtomicBool::new(visible)),
            direct: Arc::new(OnceLock::new()),
        }
    }
    pub fn get(&self) -> bool {
        self.flag.load(Ordering::Acquire)
    }
    /// Set and return whether the value changed.
    pub fn set(&self, visible: bool) -> bool {
        self.flag.swap(visible, Ordering::AcqRel) != visible
    }
    /// Flip and return the new value.
    pub fn toggle(&self) -> bool {
        let flip = |v: bool| Some(Visibility::from_bool(v).toggle().0.is_visible());
        let prev = self
            .flag
            .fetch_update(Ordering::AcqRel, Ordering::Acquire, flip)
            .unwrap_or_else(|v| v);
        !prev
    }
    /// Install the direct window handle (once, from the first `ui()` pass).
    pub fn set_direct(&self, f: DirectShow) {
        let _ = self.direct.set(f);
    }
}

/// Tell the window to show or hide. Thread-safe.
///
/// eframe 0.38 throttles repaints of an *invisible* window to one per 100 ms
/// (`INVISIBLE_WINDOW_REPAINT_INTERVAL`), so a `Visible(true)` command alone
/// takes ~100 ms to apply. When the direct handle is installed we map the
/// window right away from the calling thread; the viewport command keeps
/// eframe's own bookkeeping in sync and is the fallback before the first frame.
pub fn apply_visibility(ctx: &egui::Context, vis: &SharedVisibility, visible: bool) {
    if let Some(direct) = vis.direct.get() {
        direct(visible);
    }
    ctx.send_viewport_cmd_to(ViewportId::ROOT, ViewportCommand::Visible(visible));
    if visible {
        ctx.send_viewport_cmd_to(ViewportId::ROOT, ViewportCommand::Focus);
    }
    ctx.request_repaint_of(ViewportId::ROOT);
}

/// Toggle from any thread (hotkey thread, `--measure` driver).
pub fn toggle_from_any_thread(ctx: &egui::Context, vis: &SharedVisibility) -> bool {
    let now = vis.toggle();
    apply_visibility(ctx, vis, now);
    now
}

pub use platform::{register, Hotkey};

/// Windows / macOS: the `global-hotkey` crate. Its manager must be created on
/// the main thread before the event loop (on Windows the hotkey messages are
/// delivered to that thread's message queue, which winit pumps); our helper
/// thread blocks on its event channel.
#[cfg(not(target_os = "linux"))]
mod platform {
    use super::*;

    /// Keep it alive for the whole run: dropping the manager unregisters the hotkey.
    pub struct Hotkey {
        _manager: global_hotkey::GlobalHotKeyManager,
        id: u32,
    }

    /// Register Ctrl+Shift+Space. Call on the main thread before the event loop.
    pub fn register() -> Result<Hotkey, String> {
        use global_hotkey::hotkey::{Code, HotKey, Modifiers};
        let manager = global_hotkey::GlobalHotKeyManager::new().map_err(|e| e.to_string())?;
        let hk = HotKey::new(Some(Modifiers::CONTROL | Modifiers::SHIFT), Code::Space);
        manager.register(hk).map_err(|e| e.to_string())?;
        Ok(Hotkey {
            _manager: manager,
            id: hk.id(),
        })
    }

    impl Hotkey {
        /// Spawn the helper thread that turns hotkey presses into show/hide.
        pub fn spawn_listener(&mut self, ctx: egui::Context, vis: SharedVisibility) {
            let id = self.id;
            spawn("oa-hotkey", move || {
                let rx = global_hotkey::GlobalHotKeyEvent::receiver();
                // Blocks until an event arrives; Err only if the channel closes.
                while let Ok(ev) = rx.recv() {
                    if ev.id() == id && ev.state() == global_hotkey::HotKeyState::Pressed {
                        toggle_from_any_thread(&ctx, &vis);
                    }
                }
            });
        }
    }
}

/// Linux (X11, including XWayland): a passive key grab on the root window over
/// our own X connection, and a helper thread that blocks in `wait_for_event()`.
///
/// `global-hotkey` 0.11's X11 backend runs a thread that wakes every 50 ms
/// (`poll_for_event` + `sleep`), i.e. 20 wake-ups per second while hidden.
/// Doing the grab ourselves keeps the hidden overlay at zero wake-ups.
/// Same x11rb crate and features that winit/global-hotkey already pull in.
#[cfg(target_os = "linux")]
mod platform {
    use super::*;
    use x11rb::connection::Connection;
    use x11rb::protocol::xproto::{ConnectionExt as _, GrabMode, KeyButMask, ModMask};
    use x11rb::protocol::{xkb, Event};
    use x11rb::rust_connection::RustConnection;

    const XK_SPACE: u32 = 0x0020;

    pub struct Hotkey {
        conn: Option<RustConnection>,
        keycode: u8,
    }

    /// Lock modifiers that must not prevent the hotkey from matching.
    fn ignored() -> [ModMask; 4] {
        [
            ModMask::default(),
            ModMask::M2,
            ModMask::LOCK,
            ModMask::M2 | ModMask::LOCK,
        ]
    }

    /// Grab Ctrl+Shift+Space on the X root window.
    pub fn register() -> Result<Hotkey, String> {
        let (conn, screen) = RustConnection::connect(None).map_err(|e| {
            format!("no X11 display (Wayland-only sessions are not supported): {e}")
        })?;
        let root = conn.setup().roots[screen].root;
        // Report key repeat as repeated presses without fake releases.
        if let Ok(c) = xkb::ConnectionExt::xkb_use_extension(&conn, 1, 0) {
            let _ = c.reply();
            let flag = xkb::PerClientFlag::DETECTABLE_AUTO_REPEAT;
            if let Ok(c) = xkb::ConnectionExt::xkb_per_client_flags(
                &conn,
                xkb::ID::USE_CORE_KBD.into(),
                flag,
                flag,
                Default::default(),
                Default::default(),
                Default::default(),
            ) {
                let _ = c.reply();
            }
        }
        let keycode = keysym_to_keycode(&conn, XK_SPACE)?.ok_or("no keycode for Space")?;
        let mods = ModMask::CONTROL | ModMask::SHIFT;
        for m in ignored() {
            conn.grab_key(
                false,
                root,
                mods | m,
                keycode,
                GrabMode::ASYNC,
                GrabMode::ASYNC,
            )
            .map_err(|e| e.to_string())?
            .check()
            .map_err(|e| format!("Ctrl+Shift+Space is taken by another program: {e}"))?;
        }
        conn.flush().map_err(|e| e.to_string())?;
        Ok(Hotkey {
            conn: Some(conn),
            keycode,
        })
    }

    fn keysym_to_keycode(conn: &RustConnection, keysym: u32) -> Result<Option<u8>, String> {
        let setup = conn.setup();
        let (min, max) = (setup.min_keycode, setup.max_keycode);
        let map = conn
            .get_keyboard_mapping(min, max - min + 1)
            .map_err(|e| e.to_string())?
            .reply()
            .map_err(|e| e.to_string())?;
        let per = map.keysyms_per_keycode.max(1) as usize;
        Ok(map
            .keysyms
            .chunks(per)
            .position(|syms| syms.contains(&keysym))
            .map(|i| min + i as u8))
    }

    impl Hotkey {
        /// Spawn the helper thread; it owns the X connection from now on.
        pub fn spawn_listener(&mut self, ctx: egui::Context, vis: SharedVisibility) {
            let Some(conn) = self.conn.take() else { return };
            let keycode = self.keycode;
            spawn("oa-hotkey", move || {
                let relevant =
                    KeyButMask::CONTROL | KeyButMask::SHIFT | KeyButMask::MOD1 | KeyButMask::MOD4;
                let wanted = KeyButMask::CONTROL | KeyButMask::SHIFT;
                let mut held = false;
                // Blocks in the kernel until the X server sends something.
                while let Ok(ev) = conn.wait_for_event() {
                    match ev {
                        Event::KeyPress(e)
                            if e.detail == keycode && (e.state & relevant) == wanted =>
                        {
                            if !held {
                                held = true;
                                toggle_from_any_thread(&ctx, &vis);
                            }
                        }
                        Event::KeyRelease(e) if e.detail == keycode => held = false,
                        _ => {}
                    }
                }
            });
        }
    }
}

fn spawn(name: &str, f: impl FnOnce() + Send + 'static) {
    if let Err(e) = std::thread::Builder::new()
        .name(name.into())
        .stack_size(128 * 1024)
        .spawn(f)
    {
        eprintln!("overlay-anything: could not start {name} thread: {e}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shared_visibility() {
        let v = SharedVisibility::new(true);
        assert!(v.get());
        let calls = Arc::new(std::sync::Mutex::new(Vec::new()));
        let c = calls.clone();
        v.set_direct(Box::new(move |b| c.lock().unwrap().push(b)));
        apply_visibility(&egui::Context::default(), &v, false);
        assert_eq!(*calls.lock().unwrap(), vec![false], "direct handle is used");
        assert!(!v.toggle());
        assert!(!v.get());
        assert!(v.toggle());
        assert!(!v.set(true), "no change");
        assert!(v.set(false));
        let w = v.clone();
        w.toggle();
        assert!(v.get(), "clones share state");
    }

    #[test]
    fn toggle_queues_commands_without_a_window() {
        let ctx = egui::Context::default();
        let v = SharedVisibility::new(false);
        assert!(toggle_from_any_thread(&ctx, &v));
        assert!(v.get());
        // Works from another thread too (Context is Send + Sync).
        let (c2, v2) = (ctx.clone(), v.clone());
        std::thread::spawn(move || toggle_from_any_thread(&c2, &v2))
            .join()
            .unwrap();
        assert!(!v.get());
    }
}
