//! The resident's hotkey and bar on X11: one connection, one plain window whose
//! background is the bar's picture, so the X server repaints it without us.

use super::{Event, Press};
use crate::handoff::Bar;
use crate::hotkey::{self, KeyFilter};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;
use x11rb::connection::Connection;
use x11rb::properties::{WmHints, WmSizeHints, WmSizeHintsSpecification};
use x11rb::protocol::xproto::{
    AtomEnum, ButtonIndex, ChangeWindowAttributesAux, ConfigureWindowAux, ConnectionExt as _,
    CreateGCAux, CreateWindowAux, EventMask, Gcontext, ImageFormat, ImageOrder, Pixmap, PropMode,
    Screen, Window, WindowClass,
};
use x11rb::protocol::Event as XEvent;
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as _;

/// Most pixel bytes per request; every X server accepts 256 KiB.
const CHUNK: usize = 128 * 1024;

enum Msg {
    X(XEvent),
    Resident(Event),
    /// The connection to the X server broke.
    Lost,
}

/// Delivers events from other threads.
pub struct Waker(Sender<Msg>);

impl Waker {
    pub fn send(&self, e: Event) {
        let _ = self.0.send(Msg::Resident(e));
    }
}

struct Shown {
    bar: Bar,
    win: Window,
    /// The bar's picture, normal and hovered.
    pics: [Pixmap; 2],
}

pub struct Shell {
    conn: Arc<RustConnection>,
    screen: usize,
    keys: Option<KeyFilter>,
    tx: Sender<Msg>,
    rx: Receiver<Msg>,
    shown: Option<Shown>,
    press: Press,
}

/// X11 has no rule against a new window taking focus.
pub fn allow_focus(_pid: u32) {}

impl Shell {
    pub fn new(want_hotkey: bool) -> Result<Self, String> {
        // The UI would open a Wayland window, which can't be placed over the bar.
        if std::env::var_os("WAYLAND_DISPLAY").is_some_and(|v| !v.is_empty()) {
            return Err("Wayland session".into());
        }
        let grabbed = if want_hotkey {
            hotkey::register()
                .inspect_err(|e| hotkey::warn_unavailable(e))
                .ok()
        } else {
            None
        };
        let (conn, screen, keys) = match grabbed.and_then(hotkey::Hotkey::into_parts) {
            Some((c, s, k)) => (c, s, Some(k)),
            None => {
                let (c, s) = RustConnection::connect(None).map_err(|e| e.to_string())?;
                (c, s, None)
            }
        };
        let setup = conn.setup();
        let depth = setup.roots[screen].root_depth;
        let bpp = setup.pixmap_formats.iter().find(|f| f.depth == depth);
        if setup.image_byte_order != ImageOrder::LSB_FIRST
            || !bpp.is_some_and(|f| f.bits_per_pixel == 32)
        {
            return Err("unusual X11 pixel format".into());
        }
        let conn = Arc::new(conn);
        let (tx, rx) = channel();
        let (c, t) = (conn.clone(), tx.clone());
        hotkey::spawn("oa-x11", move || {
            // Blocks in the kernel until the X server sends something.
            while let Ok(e) = c.wait_for_event() {
                if t.send(Msg::X(e)).is_err() {
                    return;
                }
            }
            let _ = t.send(Msg::Lost);
        });
        Ok(Self {
            conn,
            screen,
            keys,
            tx,
            rx,
            shown: None,
            press: Press::default(),
        })
    }

    pub fn waker(&self) -> Waker {
        Waker(self.tx.clone())
    }

    /// Top-left corner of the bar in points.
    pub fn bar_position(&self) -> Option<[f32; 2]> {
        let s = &self.shown.as_ref()?.bar.shape;
        Some([s.x as f32 / s.scale, s.y as f32 / s.scale])
    }

    pub fn show(&mut self, bar: Bar) -> Result<(), String> {
        self.hide();
        self.shown = Some(self.create(bar).map_err(|e| e.to_string())?);
        Ok(())
    }

    fn root(&self) -> &Screen {
        &self.conn.setup().roots[self.screen]
    }

    fn create(&self, mut bar: Bar) -> Result<Shown, Box<dyn std::error::Error>> {
        let (conn, root) = (&*self.conn, self.root());
        let hover = super::hovered(&bar);
        let win = conn.generate_id()?;
        let gc = conn.generate_id()?;
        conn.create_gc(gc, root.root, &CreateGCAux::new())?;
        let pics = [
            self.picture(gc, &bar, &bar.rgba)?,
            self.picture(gc, &bar, &hover)?,
        ];
        conn.free_gc(gc)?;
        bar.rgba = Vec::new(); // the X server has its own copy now

        let s = &bar.shape;
        conn.create_window(
            root.root_depth,
            win,
            root.root,
            s.x as i16,
            s.y as i16,
            s.w as u16,
            s.h as u16,
            0,
            WindowClass::INPUT_OUTPUT,
            root.root_visual,
            &CreateWindowAux::new()
                .background_pixmap(pics[0])
                .event_mask(
                    EventMask::BUTTON_PRESS
                        | EventMask::BUTTON_RELEASE
                        | EventMask::BUTTON1_MOTION
                        | EventMask::ENTER_WINDOW
                        | EventMask::LEAVE_WINDOW,
                ),
        )?;
        self.set_hints(win, &bar)?;
        conn.map_window(win)?;
        conn.sync()?;
        Ok(Shown { bar, win, pics })
    }

    /// The same hints winit sets for the UI window: borderless, always on top,
    /// not in the taskbar. Plus: never takes keyboard focus.
    fn set_hints(&self, win: Window, bar: &Bar) -> Result<(), Box<dyn std::error::Error>> {
        let conn = &*self.conn;
        let atom = |name: &str| -> Result<u32, Box<dyn std::error::Error>> {
            Ok(conn.intern_atom(false, name.as_bytes())?.reply()?.atom)
        };
        let set = |prop: u32, ty: u32, v: &[u32]| {
            conn.change_property32(PropMode::REPLACE, win, prop, ty, v)
        };
        let title = b"overlay-anything";
        let utf8 = atom("UTF8_STRING")?;
        let class = b"overlay-anything\0overlay-anything\0";
        conn.change_property8(
            PropMode::REPLACE,
            win,
            AtomEnum::WM_CLASS,
            AtomEnum::STRING,
            class,
        )?;
        conn.change_property8(PropMode::REPLACE, win, atom("_NET_WM_NAME")?, utf8, title)?;
        conn.change_property8(
            PropMode::REPLACE,
            win,
            AtomEnum::WM_NAME,
            AtomEnum::STRING,
            title,
        )?;
        let states = [
            atom("_NET_WM_STATE_ABOVE")?,
            atom("_NET_WM_STATE_SKIP_TASKBAR")?,
            atom("_NET_WM_STATE_SKIP_PAGER")?,
        ];
        set(atom("_NET_WM_STATE")?, AtomEnum::ATOM.into(), &states)?;
        let cardinal = AtomEnum::CARDINAL.into();
        set(atom("_NET_WM_USER_TIME")?, cardinal, &[0])?;
        // flags = MWM_HINTS_DECORATIONS, decorations = none
        let motif = atom("_MOTIF_WM_HINTS")?;
        set(motif, motif, &[2, 0, 0, 0, 0])?;
        WmHints {
            input: Some(false),
            ..Default::default()
        }
        .set(conn, win)?;
        let s = &bar.shape;
        let size = (s.w as i32, s.h as i32);
        WmSizeHints {
            position: Some((WmSizeHintsSpecification::UserSpecified, s.x, s.y)),
            size: Some((WmSizeHintsSpecification::UserSpecified, size.0, size.1)),
            min_size: Some(size),
            max_size: Some(size),
            ..Default::default()
        }
        .set_normal_hints(conn, win)?;
        Ok(())
    }

    fn picture(
        &self,
        gc: Gcontext,
        bar: &Bar,
        rgba: &[u8],
    ) -> Result<Pixmap, Box<dyn std::error::Error>> {
        let (conn, root) = (&*self.conn, self.root());
        let (w, h) = (bar.shape.w as usize, bar.shape.h as usize);
        let bgrx: Vec<u8> = rgba
            .as_chunks::<4>()
            .0
            .iter()
            .flat_map(|p| [p[2], p[1], p[0], 0])
            .collect();
        let pic = conn.generate_id()?;
        conn.create_pixmap(root.root_depth, pic, root.root, w as u16, h as u16)?;
        let rows = (CHUNK / (w * 4)).max(1);
        for (i, part) in bgrx.chunks(rows * w * 4).enumerate() {
            conn.put_image(
                ImageFormat::Z_PIXMAP,
                pic,
                gc,
                w as u16,
                (part.len() / (w * 4)) as u16,
                0,
                (i * rows) as i16,
                0,
                root.root_depth,
                part,
            )?;
        }
        Ok(pic)
    }

    pub fn hide(&mut self) {
        if let Some(s) = self.shown.take() {
            let _ = self.conn.destroy_window(s.win);
            for p in s.pics {
                let _ = self.conn.free_pixmap(p);
            }
            let _ = self.conn.flush();
        }
        self.press = Press::default();
    }

    /// Block until something happens that the resident must act on.
    pub fn next_event(&mut self) -> Result<Event, String> {
        loop {
            match self.rx.recv() {
                Ok(Msg::Resident(e)) => return Ok(e),
                Ok(Msg::X(e)) => {
                    if let Some(e) = self.on_x(&e) {
                        return Ok(e);
                    }
                }
                Ok(Msg::Lost) | Err(_) => return Err("lost the X11 display".into()),
            }
        }
    }

    fn on_x(&mut self, e: &XEvent) -> Option<Event> {
        if self.keys.as_mut().is_some_and(|k| k.pressed(e)) {
            return Some(Event::Hotkey);
        }
        let s = self.shown.as_mut()?;
        let left = u8::from(ButtonIndex::M1);
        let mut picture = None;
        let mut out = None;
        match e {
            XEvent::EnterNotify(e) if e.event == s.win => picture = Some(s.pics[1]),
            XEvent::LeaveNotify(e) if e.event == s.win => picture = Some(s.pics[0]),
            XEvent::ButtonPress(e) if e.event == s.win && e.detail == left => {
                let at = [e.root_x.into(), e.root_y.into()];
                self.press.press(at, [s.bar.shape.x, s.bar.shape.y]);
            }
            XEvent::MotionNotify(e) if e.event == s.win => {
                if let Some([x, y]) = self.press.motion([e.root_x.into(), e.root_y.into()]) {
                    (s.bar.shape.x, s.bar.shape.y) = (x, y);
                    let to = ConfigureWindowAux::new().x(x).y(y);
                    let _ = self.conn.configure_window(s.win, &to);
                }
            }
            XEvent::ButtonRelease(e) if e.event == s.win && e.detail == left => {
                out = self.press.release(e.event_x.into(), s.bar.shape.close_from);
            }
            _ => return None,
        }
        if let Some(p) = picture {
            let attrs = ChangeWindowAttributesAux::new().background_pixmap(p);
            let _ = self.conn.change_window_attributes(s.win, &attrs);
            let _ = self.conn.clear_area(false, s.win, 0, 0, 0, 0);
        }
        let _ = self.conn.flush();
        out
    }
}
