//! overlay-anything: a lightweight always-on-top overlay to search game knowledge.
//!
//! See docs/overlay.md for controls, flags and the threading/wake-up design.

// No console window for release builds on Windows.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod app;
mod args;
mod backend;
mod handoff;
mod hotkey;
mod measure;
#[cfg(any(windows, target_os = "linux"))]
mod resident;
mod state;
#[cfg(test)]
mod synth;
mod ui;
mod ui_link;

use app::{Game, OverlayApp, WINDOW_SIZE};
use eframe::egui;
use hotkey::SharedFold;
use std::path::Path;
use std::time::Instant;

fn main() {
    let started = Instant::now();
    let args = match args::parse(std::env::args().skip(1)) {
        Ok(a) => a,
        Err(e) => {
            eprintln!("{e}");
            std::process::exit(2);
        }
    };
    if args.help {
        println!("{}", args::USAGE);
        return;
    }
    if args.version {
        println!("overlay-anything {}", env!("CARGO_PKG_VERSION"));
        return;
    }

    let env_on = |name| std::env::var_os(name).is_some_and(|v| v != "0");
    let no_hotkey = env_on("OA_NO_HOTKEY");
    let exit_after_first_frame = env_on("OA_EXIT_AFTER_FIRST_FRAME");
    // Normally this process only keeps the hotkey and the folded bar, and runs
    // the UI in a second one. The measuring modes and `--keep-loaded` use one.
    let single = args.measure || exit_after_first_frame || args.unload_after.is_none();
    #[cfg(any(windows, target_os = "linux"))]
    if !args.ui_process && !single {
        match resident::run(!no_hotkey) {
            Ok(code) => std::process::exit(code),
            Err(e) => eprintln!("overlay-anything: keeping the UI loaded ({e})"),
        }
    }
    let ui_process = args.ui_process && !single;
    let session = if ui_process {
        ui_link::read_session()
    } else {
        None
    };

    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf));
    let cwd = std::env::current_dir().ok();
    let env_pack = std::env::var("OA_PACK").ok().filter(|e| !e.is_empty());
    let bases: Vec<&Path> = [exe_dir.as_deref(), cwd.as_deref()]
        .into_iter()
        .flatten()
        .collect();
    // An explicit pack means one game; otherwise every data/<game>/ pack found.
    let found = if args.pack.is_some() || env_pack.is_some() {
        Vec::new()
    } else {
        args::discover_packs(&bases)
    };
    let packs = if found.is_empty() {
        vec![args::resolve_pack(
            args.pack.as_deref(),
            env_pack.as_deref(),
            exe_dir.as_deref(),
            cwd.as_deref(),
            Path::exists,
        )]
    } else {
        found
    };
    let games: Vec<Game> = packs.into_iter().map(Game::at).collect();

    let unfolded = session.is_some() || args.unfolded_at_start();
    let vis = SharedFold::new(unfolded);

    // The hotkey manager must be created on the main thread before the event
    // loop and kept alive until exit (dropping it unregisters the hotkey).
    // The resident has it already when this is its UI process.
    let mut hotkey = if no_hotkey || ui_process {
        None
    } else {
        hotkey::register()
            .inspect_err(|e| hotkey::warn_unavailable(e))
            .ok()
    };

    let options = native_options(session.as_ref());
    // OA_TRACE=1: print first-frame time and fold changes (used by scripts/measure_overlay.sh).
    // The UI process's stdout belongs to the resident.
    let trace = env_on("OA_TRACE") && !ui_process;
    let measure_on = args.measure || exit_after_first_frame || trace;
    let grace = args.unload_after.map(std::time::Duration::from_secs);
    let measure_queries = vec![
        "abi".to_string(),
        "parsnip".into(),
        "pierre".into(),
        "wood".into(),
        "fish".into(),
        "spring".into(),
    ];
    let result = eframe::run_native(
        "overlay-anything",
        options,
        Box::new(move |cc| {
            app::configure_context(&cc.egui_ctx);
            let mut app = OverlayApp::new(games, vis.clone());
            if let Some(s) = session {
                app.resume(s);
            }
            if let (true, Some(grace)) = (ui_process, grace) {
                let link = ui_link::UiLink::start(cc.egui_ctx.clone(), vis.clone(), grace);
                app.link = Some(link);
            }
            if let Some(h) = hotkey.as_mut() {
                h.spawn_listener(cc.egui_ctx.clone(), vis.clone());
            }
            if measure_on {
                let mut m = measure::Measure::new(started, exit_after_first_frame);
                if args.measure {
                    m.spawn_driver(cc.egui_ctx.clone(), vis.clone(), measure_queries);
                }
                app.measure = Some(m);
            }
            // The app owns the hotkey manager, so it lives exactly as long as the event loop.
            app.hotkey = hotkey;
            Ok(Box::new(app))
        }),
    );
    if let Err(e) = result {
        eprintln!("overlay-anything: could not start the window: {e}");
        std::process::exit(1);
    }
}

fn native_options(session: Option<&handoff::Session>) -> eframe::NativeOptions {
    let mut viewport = egui::ViewportBuilder::default()
        .with_title("overlay-anything")
        .with_app_id("overlay-anything")
        .with_inner_size(WINDOW_SIZE)
        .with_min_inner_size([360.0, 240.0])
        .with_decorations(false)
        .with_transparent(true)
        .with_always_on_top()
        .with_taskbar(false)
        .with_resizable(true);
    if let Some(s) = session {
        viewport = viewport.with_inner_size(s.size).with_position(s.pos);
    }
    #[allow(unused_mut)]
    let mut opts = eframe::NativeOptions {
        viewport,
        multisampling: 0,
        depth_buffer: 0,
        stencil_buffer: 0,
        persist_window: false,
        // We only ship the default (Latin) fonts; don't load system fonts.
        system_font_fallback: false,
        dithering: false,
        centered: false,
        ..Default::default()
    };
    #[cfg(feature = "glow")]
    {
        opts.glow_options.vsync = true;
        opts.glow_options.hardware_acceleration =
            eframe::egui_glow::HardwareAcceleration::Preferred;
    }
    #[cfg(feature = "wgpu")]
    {
        if let eframe::egui_wgpu::WgpuSetup::CreateNew(c) = &mut opts.wgpu_options.wgpu_setup {
            // An overlay should never wake a discrete GPU.
            c.power_preference = eframe::wgpu::PowerPreference::LowPower;
        }
    }
    opts
}
