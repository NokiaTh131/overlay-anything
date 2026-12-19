//! overlay-anything: a lightweight always-on-top overlay to search game knowledge.
//!
//! See docs/overlay.md for controls, flags and the threading/wake-up design.

// No console window for release builds on Windows.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod app;
mod args;
mod backend;
mod hotkey;
mod measure;
mod state;
#[cfg(test)]
mod synth;
mod ui;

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

    let exit_after_first_frame =
        std::env::var_os("OA_EXIT_AFTER_FIRST_FRAME").is_some_and(|v| v != "0");
    let unfolded = args.unfolded_at_start();
    let vis = SharedFold::new(unfolded);

    // The hotkey manager must be created on the main thread before the event
    // loop and kept alive until exit (dropping it unregisters the hotkey).
    let no_hotkey = std::env::var_os("OA_NO_HOTKEY").is_some_and(|v| v != "0");
    let mut hotkey = match if no_hotkey {
        Err("disabled by OA_NO_HOTKEY".to_string())
    } else {
        hotkey::register()
    } {
        Ok(h) => Some(h),
        Err(e) => {
            eprintln!("overlay-anything: global hotkey Ctrl+Shift+Space unavailable ({e}); use the window's own shortcuts");
            None
        }
    };

    let options = native_options();
    // OA_TRACE=1: print first-frame time and fold changes (used by scripts/measure_overlay.sh).
    let trace = std::env::var_os("OA_TRACE").is_some_and(|v| v != "0");
    let measure_on = args.measure || exit_after_first_frame || trace;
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

fn native_options() -> eframe::NativeOptions {
    let viewport = egui::ViewportBuilder::default()
        .with_title("overlay-anything")
        .with_app_id("overlay-anything")
        .with_inner_size(WINDOW_SIZE)
        .with_min_inner_size([360.0, 240.0])
        .with_decorations(false)
        .with_transparent(true)
        .with_always_on_top()
        .with_taskbar(false)
        .with_resizable(true);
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
