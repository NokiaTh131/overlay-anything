# The overlay (`overlay-anything` binary, crate `oa-overlay`)

A small, transparent, borderless, always-on-top window (520x640, top-right
corner) for searching game knowledge while playing. Pure Rust: eframe/egui
with the `glow` (OpenGL) renderer by default, `wgpu` as an optional feature.
No webview, no persistence, default fonts only.

## Fold, not hide

The window never hides. Folded, it is a 44 pt cork-brown bar (same width as the
panel) that stays always on top; unfolded, the bar heads the full search and
cards panel. The hotkey thread only flips `SharedFold` and wakes the event loop;
`App::ui` resizes the window (`InnerSize`, `MinInnerSize`, `Resizable`) once per
change and remembers a user-resized panel size for the next unfold. On Windows,
folding hands keyboard focus back to the window that had it before the unfold
(normally the game) via `SetForegroundWindow`, but only while the overlay is
the active window. Sections below that describe hiding (the direct `set_visible`
path, "hidden = asleep", hidden measurements) document v0.1 and are superseded.

## Two processes: the resident and the UI

An OpenGL context keeps its driver loaded for as long as it exists, which is
most of the overlay's memory, and eframe can't drop it while running. So the
program you start is a small **resident** process (`src/resident/`) that runs
the UI as a second process (`--ui-process`, internal) and outlives it:

```
resident: hotkey + folded bar            UI: egui/eframe, OpenGL, pack
  start / unfold  ── session (JSON) ──>    opens as it was left
  hotkey          ── toggle ─────────>     folds / unfolds
  hides its bar   <── ready ──────────     first frame is on screen
  shows its bar   <── handoff ────────     folded for --unload-after seconds:
  (same pixels)   ── release ────────>     picture of the bar + session; exits
```

* **The folded bar never leaves the screen.** The UI photographs its own folded
  bar, and the resident shows that picture at the same place in a plain X11 or
  Win32 window that never takes keyboard focus. Hovering, dragging, clicking to
  unfold and the close button work the same; tooltips are the one thing missing.
* **The session** is the game, search text, selection, open cards, "Where now?"
  inputs and window size (`src/handoff.rs`). It lives in memory only; nothing is
  written to disk. Scroll positions are not kept.
* **Races**: a handoff says how many toggles the UI had seen. If the resident has
  sent more, you pressed the hotkey meanwhile, so it ignores the handoff.
* **Failures**: the UI exits when the resident goes away (its stdin closes), and
  the resident exits with the UI's code when the UI ends without a handoff.
* **One process instead**: `--keep-loaded`, `--measure`,
  `OA_EXIT_AFTER_FIRST_FRAME`, macOS and Wayland sessions.

`scripts/measure_resident.sh`, Xvfb + Mesa llvmpipe, resident set size:

| | before | now |
|---|---|---|
| folded, UI unloaded | 118 MB | **6 MB** (0.8 MB own heap) |
| unfolded | 116-120 MB | 108-111 MB + 6 MB resident |
| folded to unfolded | ~2 ms | ~2 ms within 10 s of folding, then ~95 ms |

Not measured on Windows yet; a GPU driver there may take longer to load.

## Controls

| Key / action | Effect |
|---|---|
| **Ctrl+Shift+Space** (global) | Fold to the compact bar / unfold the full panel, from anywhere |
| chevron button in the bar, or click the folded bar | Same toggle with the mouse |
| typing | Search (runs only when the trimmed text changes) |
| Up / Down | Move the selection in the result list |
| Enter or click | Open the detail card of the selected result |
| click a related entity | Open its card (cards stack) |
| Esc | Back one card; on the result list, fold to the bar |
| drag the bar | Move the window (it has no title bar) |
| X button in the bar | Close the overlay |

The detail card shows name, kind, aliases, summary, every `ext` field as
key/value rows (generic JSON rendering: nested objects become `Parent / Child`
rows, arrays of scalars are comma-joined, anything else is compact JSON),
relations grouped by label (`Loves`, `Sold at`, `Used in`... from
`RelationView::label`) with their `data` on one line. Provenance stays in the
pack (every fact keeps its source URL) but is not shown on the card.

NPC cards have a **Where now?** panel: season, day (1-28), time, weather,
hearts (0-14, empty = not specified). Defaults: spring 1, 12:00, sun. Times
accept `9:30pm`, `9pm`, `21:30`, `2130`, `930`, `1am` (= 2500), `2am` (= 2600);
a bare 24h hour before 6 counts as after midnight. The lookup
(`Pack::where_is_with`) re-runs only when an input changes, and shows the
location, the time span, the note, and the matched rule's label and priority.

The text fields have no clipboard support (the eframe `clipboard` feature is
off to save binary size and RAM); typing works normally.

## Flags and environment

| | |
|---|---|
| `--pack PATH` | Pack file. Else `$OA_PACK`, else `data/stardew/stardew.pack.sqlite` next to the executable, else in the current directory. If none exists the window shows a friendly message instead of crashing. |
| `--show` | Start unfolded (**default**, so a first-time user sees the panel). |
| `--start-folded` | Start folded to the bar (`--start-hidden` is an old alias). |
| `--unload-after SECS` | Unload the UI after this long folded (default 10). |
| `--keep-loaded` | Never unload it: one process, unfolding is always instant. |
| `--measure` | Scripted run for measurements (see below), then exit. |
| `OA_EXIT_AFTER_FIRST_FRAME=1` | Print `first_frame_ms=` (process start to first painted frame) and exit. |
| `OA_TRACE=1` | Print `ui=ready ms=` and `ui=unloaded`; with `--keep-loaded`, `renderer=`, `first_frame_ms=` and fold changes. |
| `OA_NO_HOTKEY=1` | Do not register the global hotkey (debugging / comparisons). |
| `OA_MEASURE_QUERIES=a,b,c` | Queries typed by `--measure`. |

## Architecture

```
main thread (winit event loop, ControlFlow::Wait)        helper thread "oa-hotkey"
  eframe::App::logic()  <- also runs while hidden            blocks in the kernel:
  eframe::App::ui()     <- only draws when visible             Linux: x11rb wait_for_event()
  state.rs  (pure: query, selection, nav stack,                Win/mac: global-hotkey recv()
             visibility machine, where-now parsing)          on Ctrl+Shift+Space press:
  ui.rs     (thin drawing)                                     SharedVisibility::toggle()
  backend.rs (Backend trait over oa_core::Pack)                ctx.send_viewport_cmd_to(ROOT, Visible(v) [+ Focus])
                                                               ctx.request_repaint_of(ROOT)  -> wakes the loop
```

* **One source of truth for visibility**: `SharedVisibility` (an `AtomicBool`
  flipped through the pure `Visibility` state machine). Whoever changes it (the
  hotkey thread, Esc in the UI, the `--measure` driver) also sends the viewport
  command. `App::logic` reconciles the UI state (e.g. focus the search box on show).
* **Show path from the helper thread**: `send_viewport_cmd_to` and
  `request_repaint_of` are thread-safe on `egui::Context`; `request_repaint`
  wakes winit through its event-loop proxy. eframe 0.38 then runs a pass: for
  an invisible window it runs `App::logic` only (no egui pass, no painting) and
  still processes viewport commands, so `Visible(true)` gets applied even
  though `ui()` is not called while hidden (documented 0.38 behaviour:
  `App::logic` docs, `run.rs` handling of invisible windows).
  But eframe throttles repaints of invisible windows to one per 100 ms
  (`INVISIBLE_WINDOW_REPAINT_INTERVAL`, a Windows busy-loop fix), which made
  every show take ~100 ms. So on the first frame the app also hands the helper
  thread a clone of winit's `Arc<Window>` (`Frame::winit_window`, `Send + Sync`;
  on Windows winit forwards the call to the UI thread) and the helper thread
  calls `set_visible(true)` + `focus_window()` directly, then sends the
  viewport command (keeps eframe's bookkeeping in sync; also the fallback
  before the first frame) and requests a repaint. Measured hotkey-path toggle
  to first `ui()` pass: 101 ms with the command alone, 2 ms with the direct call.
* **Hidden = asleep**: `ui()` returns immediately while hidden (draws and
  requests nothing), no timers exist, the helper thread sleeps in a blocking
  read, and the event loop sleeps in `ControlFlow::Wait`. Measured 0 CPU ticks
  over 10 s hidden (Linux).
* **Idle while visible**: no continuous repaint. Cursor blink, fade and
  scroll animations are disabled (each would be a stream of repaints); egui
  repaints only on input or state change.
* **Start hidden**: eframe always maps the window after the first painted
  frame; with `--start-hidden` the first `ui()` pass sends `Visible(false)`,
  which eframe processes right after that map in the same iteration (the first
  frame is transparent and empty anyway).
* **Position**: on the first pass the window moves to the monitor's top-right
  corner (16 pt margin) using `ViewportInfo::monitor_size` (unknown before the
  window exists). Wayland does not allow clients to position windows.
* **Memory knobs**: no `persistence`, `accesskit`, `clipboard`, `links` or
  `system_fonts` features; `system_font_fallback: false`; no MSAA, depth or
  stencil buffers; vsync on; `HardwareAcceleration::Preferred` (glow) /
  `PowerPreference::LowPower` (wgpu, never wakes a discrete GPU); egui's font
  atlas width is capped at 2048 px (it defaults to the GPU's max texture side,
  often 16384); egui memory is never persisted.
* **Global hotkey implementation**: on Windows/macOS the `global-hotkey` crate
  (manager created on the main thread before the event loop and owned by the
  app). On Linux the overlay grabs the key itself on the X root window with
  x11rb (same crate/features winit already uses) because `global-hotkey`
  0.11's X11 backend wakes every 50 ms (`poll_for_event` + `sleep(50ms)`),
  which showed up as 0.1-0.4 % CPU when hidden. Ctrl+Shift+Space is matched
  with CapsLock/NumLock in any state; key auto-repeat does not re-toggle.
* **Esc fallback**: if the global hotkey cannot be registered (taken by another
  program, Wayland-only session), the app logs it and keeps running; Ctrl+Shift+Space
  still hides the window while it has focus.
* **Windows**: release builds use `#![windows_subsystem = "windows"]` (no
  console window).

## Verified on Linux (Xvfb + Mesa, no window manager)

`scripts/measure_overlay.sh` reproduces all of this.

* Window opens transparent, borderless, top-right (x=1384, y=16 on 1920x1080).
* `--start-hidden` starts unmapped; the global hotkey (sent through XTest) maps
  it, a second press unmaps it, a third maps it again (show path from the
  helper thread while hidden works).
* Typing, Enter (detail card), Esc (back), Esc (hide) work once the window
  has keyboard focus.
* Hidden: 0 CPU ticks in 10 s, no passes run.
* Visible idle: 0 passes over 5 s.

Not verified / known limits:

* **Keyboard focus on show**: egui sends `ViewportCommand::Focus`, which winit
  turns into a `_NET_ACTIVE_WINDOW` request. Xvfb has no window manager, so
  the tests set focus with `xdotool windowfocus`. Real WMs (Mutter, KWin...)
  may apply focus-stealing prevention and only flash the window.
* **Windows**: cross-compiled only (`x86_64-pc-windows-gnu`), never run. Not
  verified: global-hotkey delivery, show/hide of an invisible window (eframe
  0.38 has explicit handling because invisible windows get no `WM_PAINT`),
  `SetForegroundWindow` focus after the hotkey, transparency, always-on-top
  over a fullscreen game (exclusive fullscreen games will cover any overlay;
  borderless-windowed games are needed), `with_taskbar(false)`.
* **Wayland**: no global hotkey (needs X11 or XWayland), no positioning, no
  always-on-top guarantees. Run with `WAYLAND_DISPLAY=` unset to force XWayland.
* **macOS**: not built.
* Real GPU drivers: measured only on llvmpipe/lavapipe (software); see the
  numbers in the integration report.

## Measuring

```
scripts/measure_overlay.sh              # builds glow + wgpu release, measures both
NO_BUILD=1 scripts/measure_overlay.sh   # reuse binaries
```

`--measure` prints `first_frame_ms`, then `PHASE <name> rss_kb anon_kb
file_kb pss_kb hwm_kb threads cpu_ticks` at: visible idle (start/end of 5 s),
after typing the queries (one search per keystroke, open/close a card each),
hidden (start/end of 10 s), and re-shown, plus `cpu_visible_idle_pct`,
`cpu_hidden_pct`, `show_to_ui_ms` (hotkey-path toggle to first `ui()` pass)
and the renderer string. `anon_kb` is the app's own heap plus driver buffers;
`file_kb` is mapped libraries (with llvmpipe mostly libLLVM, shared between
processes and absent with a hardware driver).

### Results (2026-12-19, 4-core VM, Xvfb, Mesa 25.2 software rendering, synthetic 1,240-entity pack)

| | glow (default) | wgpu → Vulkan (lavapipe) | wgpu → GL (EGL) |
|---|---|---|---|
| Linux binary (stripped, fat LTO) | 9.4 MB | 13.4 MB | same binary |
| Windows `.exe` (x86_64-pc-windows-gnu, glow) | 7.6 MB | not built | |
| first painted frame (median of 5, warm) | ~60 ms | ~83 ms | ~80 ms |
| RSS visible idle (anon / file-backed) | 108 MB (34 / 73) | 135 MB (40 / 92) | 119 MB (38 / 79) |
| RSS after 30 searches + 6 cards | 111 MB | 142 MB | 122 MB |
| RSS hidden | 111 MB | 142 MB | 122 MB |
| PSS hidden | 88 MB | 120 MB | 99 MB |
| threads | 12 | 24 | 12 |
| CPU visible idle (5 s) / hidden (10 s) | 0 / 0 ticks | 0 / 0 | 0 / 0 |
| hotkey-path show → first `ui()` | 2 ms | 2 ms | 2 ms |

The RSS targets (< 30 MB hidden, < 60 MB visible) are **not** met under
llvmpipe: ~73 MB of the RSS is file-backed Mesa/LLVM code (libLLVM alone is
54 MB) and the 20 MB `[heap]` includes llvmpipe's framebuffers and JIT
state. Hiding the window does not release GPU-side memory (eframe keeps the GL
context and surface). Hardware-driver numbers still need measuring on real
machines.
