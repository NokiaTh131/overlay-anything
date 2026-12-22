//! Global hotkey (Ctrl+Shift+Space) and the cross-thread fold/unfold path.
//!
//! Path:
//!   OS hotkey -> global-hotkey's channel -> our helper thread (blocked in `recv()`)
//!   -> `SharedFold::toggle()` -> `request_repaint_of(ROOT)` (wakes winit's event
//!   loop through its proxy) -> `App::logic` sees the new flag and resizes the
//!   window (see `app.rs`).
//!
//! The window is always mapped (folded is just small), so eframe never throttles
//! it the way it throttles invisible windows; no direct window handle is needed.
//! Nothing here polls: the helper thread sleeps in `recv()` and the event loop
//! sleeps in `ControlFlow::Wait` until the next OS event.

use crate::state::Fold;
use eframe::egui::{self, ViewportId};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

/// The single source of truth for "should the window be unfolded", shared
/// between the UI thread and the hotkey thread.
#[derive(Clone, Debug)]
pub struct SharedFold {
    flag: Arc<AtomicBool>,
}

impl SharedFold {
    pub fn new(unfolded: bool) -> Self {
        Self {
            flag: Arc::new(AtomicBool::new(unfolded)),
        }
    }
    pub fn get(&self) -> bool {
        self.flag.load(Ordering::Acquire)
    }
    /// Set and return whether the value changed.
    pub fn set(&self, unfolded: bool) -> bool {
        self.flag.swap(unfolded, Ordering::AcqRel) != unfolded
    }
    /// Flip and return the new value.
    pub fn toggle(&self) -> bool {
        let flip = |v: bool| Some(Fold::from_bool(v).toggle().0.is_unfolded());
        let prev = self
            .flag
            .try_update(Ordering::AcqRel, Ordering::Acquire, flip)
            .unwrap_or_else(|v| v);
        !prev
    }
}

/// Wake the UI thread so `App::logic` applies the current fold state. Thread-safe.
pub fn apply_fold(ctx: &egui::Context) {
    ctx.request_repaint_of(ViewportId::ROOT);
}

/// Toggle from any thread (hotkey thread, `--measure` driver).
pub fn toggle_from_any_thread(ctx: &egui::Context, vis: &SharedFold) -> bool {
    let now = vis.toggle();
    apply_fold(ctx);
    now
}

/// Tell the user the global hotkey is off, and why.
pub fn warn_unavailable(why: &str) {
    eprintln!("overlay-anything: global hotkey Ctrl+Shift+Space unavailable ({why}); use the window's own shortcuts");
}

#[cfg(target_os = "linux")]
pub use platform::KeyFilter;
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
        /// Spawn the helper thread that turns hotkey presses into fold/unfold.
        pub fn spawn_listener(&mut self, ctx: egui::Context, vis: SharedFold) {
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
/// (`poll_for_event` + `sleep`), i.e. 20 wake-ups per second while idle.
/// Doing the grab ourselves keeps the idle overlay at zero wake-ups.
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
        /// The connection and its default screen, until a listener takes them.
        conn: Option<(RustConnection, usize)>,
        keycode: u8,
    }

    /// Picks the hotkey's presses out of the X event stream, without key repeat.
    pub struct KeyFilter {
        keycode: u8,
        held: bool,
    }

    impl KeyFilter {
        pub fn pressed(&mut self, ev: &Event) -> bool {
            let relevant =
                KeyButMask::CONTROL | KeyButMask::SHIFT | KeyButMask::MOD1 | KeyButMask::MOD4;
            let wanted = KeyButMask::CONTROL | KeyButMask::SHIFT;
            match ev {
                Event::KeyPress(e)
                    if e.detail == self.keycode && (e.state & relevant) == wanted =>
                {
                    !std::mem::replace(&mut self.held, true)
                }
                Event::KeyRelease(e) if e.detail == self.keycode => {
                    self.held = false;
                    false
                }
                _ => false,
            }
        }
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
            conn: Some((conn, screen)),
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
        /// The X connection holding the grab, its default screen, and the filter.
        pub fn into_parts(self) -> Option<(RustConnection, usize, KeyFilter)> {
            let (conn, screen) = self.conn?;
            let keys = KeyFilter {
                keycode: self.keycode,
                held: false,
            };
            Some((conn, screen, keys))
        }

        /// Spawn the helper thread; it owns the X connection from now on.
        pub fn spawn_listener(&mut self, ctx: egui::Context, vis: SharedFold) {
            let taken = Hotkey {
                conn: self.conn.take(),
                keycode: self.keycode,
            };
            let Some((conn, _, mut keys)) = taken.into_parts() else {
                return;
            };
            spawn("oa-hotkey", move || {
                // Blocks in the kernel until the X server sends something.
                while let Ok(ev) = conn.wait_for_event() {
                    if keys.pressed(&ev) {
                        toggle_from_any_thread(&ctx, &vis);
                    }
                }
            });
        }
    }
}

pub fn spawn(name: &str, f: impl FnOnce() + Send + 'static) {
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
    fn shared_fold() {
        let v = SharedFold::new(true);
        assert!(v.get());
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
        let v = SharedFold::new(false);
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
