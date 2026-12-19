//! `--measure`: a scripted run that drives the real app (show, type searches,
//! open a card, hide through the same cross-thread path as the hotkey, stay
//! hidden, show again) and prints RSS/PSS/CPU and timings at each phase.
//!
//! Also `OA_EXIT_AFTER_FIRST_FRAME=1`: print the time to the first painted
//! frame and exit (for cold-start loops).
//!
//! This module only costs anything when enabled: the driver thread exists only
//! with `--measure`, and the app checks an `Option` per pass otherwise.

use crate::hotkey::{self, SharedVisibility};
use crate::state::NavKey;
use eframe::egui;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Commands the driver sends to the UI thread.
#[derive(Debug)]
pub enum Cmd {
    Query(String),
    Key(NavKey),
    /// Leave the detail card (never hides, unlike Esc).
    Back,
    Exit,
}

/// UI-thread side of the measurement.
pub struct Measure {
    pub started: Instant,
    pub exit_after_first_frame: bool,
    rx: Option<Receiver<Cmd>>,
    first_frame_tx: Option<Sender<()>>,
    /// Set by the driver right before it toggles the window back on.
    pub show_requested_at: Arc<Mutex<Option<Instant>>>,
    ui_passes: u32,
    first_ui_done: bool,
    first_frame_reported: bool,
}

impl Measure {
    pub fn new(started: Instant, exit_after_first_frame: bool) -> Self {
        Self {
            started,
            exit_after_first_frame,
            rx: None,
            first_frame_tx: None,
            show_requested_at: Arc::new(Mutex::new(None)),
            ui_passes: 0,
            first_ui_done: false,
            first_frame_reported: false,
        }
    }

    /// Start the scripted driver thread (`--measure`).
    pub fn spawn_driver(
        &mut self,
        ctx: egui::Context,
        vis: SharedVisibility,
        queries: Vec<String>,
    ) {
        let (tx, rx) = channel();
        let (ff_tx, ff_rx) = channel();
        self.rx = Some(rx);
        self.first_frame_tx = Some(ff_tx);
        let show_at = self.show_requested_at.clone();
        let started = self.started;
        std::thread::spawn(move || driver(ctx, vis, tx, ff_rx, show_at, started, queries));
    }

    /// Called at the start of every `App::logic`.
    pub fn on_logic(&mut self, ctx: &egui::Context) -> Vec<Cmd> {
        if self.first_ui_done && !self.first_frame_reported {
            // A logic call after the first ui pass means the first frame was painted.
            self.first_frame_reported = true;
            let ms = self.started.elapsed().as_secs_f64() * 1000.0;
            println!("first_frame_ms={ms:.1}");
            if let Some(tx) = self.first_frame_tx.take() {
                let _ = tx.send(());
            }
            if self.exit_after_first_frame {
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
        }
        match &self.rx {
            Some(rx) => rx.try_iter().collect(),
            None => Vec::new(),
        }
    }

    /// Called at the end of every `App::ui` that drew the UI.
    pub fn on_ui(&mut self, ctx: &egui::Context) {
        self.ui_passes += 1;
        if !self.first_ui_done {
            self.first_ui_done = true;
            ctx.request_repaint(); // one more pass so `on_logic` can see that the frame was painted
        }
        if let Some(t) = self
            .show_requested_at
            .lock()
            .ok()
            .and_then(|mut g| g.take())
        {
            println!("show_to_ui_ms={:.1}", t.elapsed().as_secs_f64() * 1000.0);
        }
    }

    pub fn ui_passes(&self) -> u32 {
        self.ui_passes
    }
}

/// Process memory/CPU snapshot from /proc (Linux only; empty elsewhere).
#[derive(Debug, Default, Clone, Copy)]
pub struct Sample {
    pub rss_kb: u64,
    pub hwm_kb: u64,
    pub pss_kb: u64,
    /// Anonymous (heap, GPU-driver buffers in system RAM) vs file-backed (mapped libraries) RSS.
    pub anon_kb: u64,
    pub file_kb: u64,
    /// utime + stime in clock ticks.
    pub cpu_ticks: u64,
    pub threads: u64,
}

pub fn sample() -> Sample {
    let mut s = Sample::default();
    let field = |text: &str, key: &str| -> u64 {
        text.lines()
            .find(|l| l.starts_with(key))
            .and_then(|l| l.split_whitespace().nth(1))
            .and_then(|v| v.parse().ok())
            .unwrap_or(0)
    };
    if let Ok(t) = std::fs::read_to_string("/proc/self/status") {
        s.rss_kb = field(&t, "VmRSS:");
        s.hwm_kb = field(&t, "VmHWM:");
        s.threads = field(&t, "Threads:");
        s.anon_kb = field(&t, "RssAnon:");
        s.file_kb = field(&t, "RssFile:");
    }
    if let Ok(t) = std::fs::read_to_string("/proc/self/smaps_rollup") {
        s.pss_kb = field(&t, "Pss:");
    }
    if let Ok(t) = std::fs::read_to_string("/proc/self/stat") {
        // Fields after the ")" of the comm field; utime is field 14, stime 15 (1-based).
        if let Some(rest) = t.rsplit_once(')').map(|(_, r)| r) {
            let f: Vec<&str> = rest.split_whitespace().collect();
            let get = |i: usize| f.get(i).and_then(|v| v.parse::<u64>().ok()).unwrap_or(0);
            s.cpu_ticks = get(11) + get(12);
        }
    }
    s
}

fn report(phase: &str, started: Instant) -> Sample {
    let s = sample();
    println!(
        "PHASE {phase} t_ms={:.0} rss_kb={} anon_kb={} file_kb={} pss_kb={} hwm_kb={} threads={} cpu_ticks={}",
        started.elapsed().as_secs_f64() * 1000.0,
        s.rss_kb,
        s.anon_kb,
        s.file_kb,
        s.pss_kb,
        s.hwm_kb,
        s.threads,
        s.cpu_ticks
    );
    s
}

/// Clock ticks per second; Linux has used 100 (USER_HZ) on every mainstream config.
const TICKS_PER_SEC: f64 = 100.0;

fn driver(
    ctx: egui::Context,
    vis: SharedVisibility,
    tx: Sender<Cmd>,
    first_frame: Receiver<()>,
    show_at: Arc<Mutex<Option<Instant>>>,
    started: Instant,
    queries: Vec<String>,
) {
    let send = |c: Cmd| {
        let _ = tx.send(c);
        ctx.request_repaint();
    };
    let sleep = |ms: u64| std::thread::sleep(Duration::from_millis(ms));
    if first_frame.recv().is_err() {
        return;
    }
    // Make sure we're visible for the first phases even with --start-hidden.
    if !vis.get() {
        hotkey::toggle_from_any_thread(&ctx, &vis);
    }
    sleep(2000);
    let a = report("visible_idle", started);
    sleep(5000);
    let b = report("visible_idle_end", started);
    println!("cpu_visible_idle_pct={:.2}", cpu_pct(a, b, 5.0));

    for q in &queries {
        // Type it character by character, like a user (one search per keystroke).
        let mut typed = String::new();
        for ch in q.chars() {
            typed.push(ch);
            send(Cmd::Query(typed.clone()));
            sleep(60);
        }
        sleep(200);
        send(Cmd::Key(NavKey::Down));
        sleep(60);
        send(Cmd::Key(NavKey::Enter));
        sleep(300);
        send(Cmd::Back);
        sleep(200);
    }
    sleep(1500);
    report("searched", started);

    // Hide through the same path the hotkey thread uses.
    hotkey::toggle_from_any_thread(&ctx, &vis);
    sleep(1500);
    let h0 = report("hidden", started);
    sleep(10_000);
    let h1 = report("hidden_end", started);
    println!("cpu_hidden_pct={:.3}", cpu_pct(h0, h1, 10.0));

    if let Ok(mut g) = show_at.lock() {
        *g = Some(Instant::now());
    }
    hotkey::toggle_from_any_thread(&ctx, &vis);
    sleep(1500);
    report("reshown", started);
    send(Cmd::Exit);
}

fn cpu_pct(a: Sample, b: Sample, secs: f64) -> f64 {
    (b.cpu_ticks.saturating_sub(a.cpu_ticks)) as f64 / TICKS_PER_SEC / secs * 100.0
}
