//! The resident's hotkey and bar on Windows: one hidden-until-needed popup
//! window, plain GDI, and a message loop that sleeps in `GetMessageW`.

use super::{Event, Press};
use crate::handoff::{Bar, BarShape};
use std::cell::RefCell;
use std::collections::VecDeque;
use std::sync::mpsc::{channel, Receiver, Sender};
use windows_sys::Win32::Foundation::{GetLastError, HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    BeginPaint, EndPaint, InvalidateRect, SetDIBitsToDevice, BITMAPINFO, BITMAPINFOHEADER, BI_RGB,
    DIB_RGB_COLORS, PAINTSTRUCT,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::HiDpi::{
    SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    RegisterHotKey, ReleaseCapture, SetCapture, TrackMouseEvent, MOD_CONTROL, MOD_NOREPEAT,
    MOD_SHIFT, TME_LEAVE, TRACKMOUSEEVENT, VK_SPACE,
};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

const WM_MOUSELEAVE: u32 = 0x02A3;
/// "Look in the channel", posted by [`Waker`].
const WM_WAKE: u32 = WM_APP;

/// What the window procedure needs. Never borrow it across a Win32 call that
/// can send messages: the procedure would run again inside the borrow.
#[derive(Default)]
struct State {
    shape: BarShape,
    /// BGRA pixels, normal and hovered.
    pics: [Vec<u8>; 2],
    hover: bool,
    press: Press,
    events: VecDeque<Event>,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::default();
}

fn with<R>(f: impl FnOnce(&mut State) -> R) -> R {
    STATE.with(|s| f(&mut s.borrow_mut()))
}

/// Delivers events from other threads.
pub struct Waker {
    tx: Sender<Event>,
    hwnd: HWND,
}

impl Waker {
    pub fn send(&self, e: Event) {
        let _ = self.tx.send(e);
        // SAFETY: posting to a window handle is allowed from any thread.
        unsafe { PostMessageW(self.hwnd, WM_WAKE, 0, 0) };
    }
}

pub struct Shell {
    hwnd: HWND,
    shown: bool,
    tx: Sender<Event>,
    rx: Receiver<Event>,
}

/// Let the UI process take the keyboard. We may give that right away because
/// the user's last key press or click went to us.
pub fn allow_focus(pid: u32) {
    // SAFETY: no pointers; fails harmlessly if we do not hold the right.
    unsafe { AllowSetForegroundWindow(pid) };
}

impl Shell {
    pub fn new(want_hotkey: bool) -> Result<Self, String> {
        let class: Vec<u16> = "overlay-anything-bar\0".encode_utf16().collect();
        let title: Vec<u16> = "overlay-anything\0".encode_utf16().collect();
        // SAFETY: `class` and `title` are NUL-terminated and outlive the calls;
        // `wnd_proc` has the required signature and lives forever.
        let hwnd = unsafe {
            // Work in physical pixels, like the UI process.
            SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
            let module = GetModuleHandleW(std::ptr::null());
            let mut wc: WNDCLASSW = std::mem::zeroed();
            wc.lpfnWndProc = Some(wnd_proc);
            wc.hInstance = module;
            wc.hCursor = LoadCursorW(0, IDC_ARROW);
            wc.lpszClassName = class.as_ptr();
            RegisterClassW(&wc);
            CreateWindowExW(
                WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                class.as_ptr(),
                title.as_ptr(),
                WS_POPUP,
                0,
                0,
                0,
                0,
                0,
                0,
                module,
                std::ptr::null(),
            )
        };
        if hwnd == 0 {
            // SAFETY: no arguments.
            return Err(format!("CreateWindowExW failed: {}", unsafe {
                GetLastError()
            }));
        }
        // SAFETY: registers with our own window; Windows drops it at exit.
        if want_hotkey
            && unsafe {
                RegisterHotKey(
                    hwnd,
                    1,
                    MOD_CONTROL | MOD_SHIFT | MOD_NOREPEAT,
                    VK_SPACE.into(),
                )
            } == 0
        {
            crate::hotkey::warn_unavailable("taken by another program");
        }
        let (tx, rx) = channel();
        Ok(Self {
            hwnd,
            shown: false,
            tx,
            rx,
        })
    }

    pub fn waker(&self) -> Waker {
        Waker {
            tx: self.tx.clone(),
            hwnd: self.hwnd,
        }
    }

    /// Top-left corner of the bar in points.
    pub fn bar_position(&self) -> Option<[f32; 2]> {
        self.shown.then(|| {
            with(|s| {
                [
                    s.shape.x as f32 / s.shape.scale,
                    s.shape.y as f32 / s.shape.scale,
                ]
            })
        })
    }

    pub fn show(&mut self, bar: Bar) -> Result<(), String> {
        let hover = super::hovered(&bar);
        let s = bar.shape.clone();
        with(|st| {
            st.pics = [bgra(&bar.rgba), bgra(&hover)];
            st.shape = bar.shape;
            st.hover = false;
            st.press = Press::default();
        });
        // SAFETY: plain calls on our own window, on the thread that made it.
        let ok = unsafe {
            InvalidateRect(self.hwnd, std::ptr::null(), 0);
            SetWindowPos(
                self.hwnd,
                HWND_TOPMOST,
                s.x,
                s.y,
                s.w as i32,
                s.h as i32,
                SWP_NOACTIVATE | SWP_SHOWWINDOW,
            )
        };
        self.shown = ok != 0;
        if self.shown {
            Ok(())
        } else {
            Err("SetWindowPos failed".into())
        }
    }

    pub fn hide(&mut self) {
        // SAFETY: plain call on our own window.
        unsafe { ShowWindow(self.hwnd, SW_HIDE) };
        self.shown = false;
        with(|s| {
            s.pics = Default::default();
            s.press = Press::default();
        });
    }

    /// Block until something happens that the resident must act on.
    pub fn next_event(&mut self) -> Result<Event, String> {
        loop {
            if let Some(e) = with(|s| s.events.pop_front()) {
                return Ok(e);
            }
            if let Ok(e) = self.rx.try_recv() {
                return Ok(e);
            }
            // SAFETY: `msg` is a valid out pointer; sleeps until a message comes.
            unsafe {
                let mut msg: MSG = std::mem::zeroed();
                if GetMessageW(&mut msg, 0, 0, 0) <= 0 {
                    return Err("the message loop ended".into());
                }
                DispatchMessageW(&msg);
            }
        }
    }
}

impl Drop for Shell {
    fn drop(&mut self) {
        // SAFETY: our own window, on the thread that made it.
        unsafe { DestroyWindow(self.hwnd) };
    }
}

fn bgra(rgba: &[u8]) -> Vec<u8> {
    rgba.as_chunks::<4>()
        .0
        .iter()
        .flat_map(|p| [p[2], p[1], p[0], 0xff])
        .collect()
}

fn pointer() -> [i32; 2] {
    let mut p = POINT { x: 0, y: 0 };
    // SAFETY: `p` is a valid out pointer.
    unsafe { GetCursorPos(&mut p) };
    [p.x, p.y]
}

unsafe extern "system" fn wnd_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_HOTKEY => with(|s| s.events.push_back(Event::Hotkey)),
        // Asked to close from outside, e.g. by an installer or at log-off.
        WM_CLOSE => with(|s| s.events.push_back(Event::Close)),
        WM_MOUSEACTIVATE => return MA_NOACTIVATE as LRESULT,
        WM_ERASEBKGND => return 1,
        WM_PAINT => paint(hwnd),
        WM_LBUTTONDOWN => {
            let at = pointer();
            with(|s| s.press.press(at, [s.shape.x, s.shape.y]));
            SetCapture(hwnd);
        }
        WM_MOUSEMOVE => {
            let at = pointer();
            let (entered, to) = with(|s| {
                let entered = !std::mem::replace(&mut s.hover, true);
                let to = s.press.motion(at);
                if let Some([x, y]) = to {
                    (s.shape.x, s.shape.y) = (x, y);
                }
                (entered, to)
            });
            if entered {
                let mut t = TRACKMOUSEEVENT {
                    cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: hwnd,
                    dwHoverTime: 0,
                };
                TrackMouseEvent(&mut t);
                InvalidateRect(hwnd, std::ptr::null(), 0);
            }
            if let Some([x, y]) = to {
                let flags = SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE;
                SetWindowPos(hwnd, 0, x, y, 0, 0, flags);
            }
        }
        WM_MOUSELEAVE => {
            with(|s| s.hover = false);
            InvalidateRect(hwnd, std::ptr::null(), 0);
        }
        WM_LBUTTONUP => {
            // Low word of lParam: x inside the window, signed.
            let x = i32::from(lp as u16 as i16);
            with(|s| {
                let e = s.press.release(x, s.shape.close_from);
                s.events.extend(e);
            });
            ReleaseCapture();
        }
        _ => return DefWindowProcW(hwnd, msg, wp, lp),
    }
    0
}

/// Copy the bar's picture to the window.
unsafe fn paint(hwnd: HWND) {
    let mut ps: PAINTSTRUCT = std::mem::zeroed();
    let dc = BeginPaint(hwnd, &mut ps);
    with(|s| {
        let (w, h) = (s.shape.w, s.shape.h);
        let px = &s.pics[usize::from(s.hover)];
        if dc == 0 || px.is_empty() || px.len() != w as usize * h as usize * 4 {
            return;
        }
        let mut info: BITMAPINFO = std::mem::zeroed();
        info.bmiHeader = BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: w as i32,
            biHeight: -(h as i32), // top row first
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB,
            ..std::mem::zeroed()
        };
        let bits = px.as_ptr().cast();
        SetDIBitsToDevice(dc, 0, 0, w, h, 0, 0, 0, h, bits, &info, DIB_RGB_COLORS);
    });
    EndPaint(hwnd, &ps);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::handoff::{sample, FromUi};
    use windows_sys::Win32::Graphics::Gdi::{GetDC, GetPixel, ReleaseDC};
    use windows_sys::Win32::System::ProcessStatus::{
        K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS,
    };
    use windows_sys::Win32::System::Threading::GetCurrentProcess;

    /// Drives the real window: the only part of the overlay CI can run on
    /// Windows, where the runners have no usable OpenGL.
    #[test]
    fn bar_window() {
        let mut shell = Shell::new(false).unwrap();
        assert_eq!(shell.bar_position(), None);
        let bar = sample::bar();
        shell.show(bar.clone()).unwrap();
        assert_eq!(shell.bar_position(), Some([10.0, 20.0]));
        // SAFETY: test-only calls on our own window and process.
        unsafe {
            assert_ne!(IsWindowVisible(shell.hwnd), 0);
            assert_ne!(GetForegroundWindow(), shell.hwnd, "must not take focus");
            let ex = GetWindowLongPtrW(shell.hwnd, GWL_EXSTYLE) as u32;
            assert_ne!(ex & WS_EX_TOPMOST, 0);

            // Post a click on the bar, then one on its close button.
            for x in [30, 90] {
                PostMessageW(shell.hwnd, WM_LBUTTONDOWN, 0, x);
                PostMessageW(shell.hwnd, WM_LBUTTONUP, 0, x);
            }
        }
        assert_eq!(shell.next_event(), Ok(Event::Unfold));
        assert_eq!(shell.next_event(), Ok(Event::Close));

        let waker = shell.waker();
        std::thread::spawn(move || waker.send(Event::Ui(1, FromUi::Ready)))
            .join()
            .unwrap();
        assert_eq!(shell.next_event(), Ok(Event::Ui(1, FromUi::Ready)));

        // SAFETY: as above.
        unsafe {
            let dc = GetDC(shell.hwnd);
            println!("pixel at 50,10: {:#08x}", GetPixel(dc, 50, 10));
            ReleaseDC(shell.hwnd, dc);
            let mut m: PROCESS_MEMORY_COUNTERS = std::mem::zeroed();
            let size = std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
            K32GetProcessMemoryInfo(GetCurrentProcess(), &mut m, size);
            let mb = |b: usize| b as f64 / 1e6;
            println!(
                "resident memory (test process): working set {:.1} MB, private {:.1} MB",
                mb(m.WorkingSetSize),
                mb(m.PagefileUsage)
            );
        }
        shell.hide();
        assert_eq!(shell.bar_position(), None);
    }
}
