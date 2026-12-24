#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod decode;
mod fileops;
mod fonts;
mod formats;
mod gl_canvas;
mod image_cache;
mod metadata;
mod psd;
mod raw;
mod resample;
mod single_instance;
mod storage;
mod trace;
mod ui_kit;
mod updater;
mod wic;
mod win_assoc;

use std::path::PathBuf;
use std::sync::Arc;

use app::{RustViewerApp, StartupPreload};

const APP_ICON_RGBA: &[u8] = include_bytes!("../assets/icon_64.rgba");

fn main() -> eframe::Result<()> {
    trace::stage("main");
    let mut new_window = false;
    let mut initial_file: Option<PathBuf> = None;

    for arg in std::env::args_os().skip(1) {
        let s = arg.to_string_lossy();
        if s == "--register" {
            let _ = win_assoc::register_current_exe();
            return Ok(());
        } else if s == "--unregister" {
            win_assoc::unregister();
            return Ok(());
        } else if s == "--new-window" {
            new_window = true;
        } else if initial_file.is_none() {
            initial_file = Some(PathBuf::from(arg));
        }
    }

    // Leftover `.old` / `.new` from a previous self-update (zero cost when absent).
    updater::cleanup_old_update_files();

    // Hand the path to an already-running window (Named Pipe, ~1-3 ms) and exit.
    if !new_window && single_instance::try_forward_to_existing(initial_file.as_deref()) {
        trace::stage("forwarded to running window");
        return Ok(());
    }

    // workspace.json, UI/JP fonts and the initial image decode run in parallel with
    // Win32 window + OpenGL context creation.
    let preload = StartupPreload::spawn(initial_file.clone());

    let icon = Arc::new(egui::IconData {
        rgba: APP_ICON_RGBA.to_vec(),
        width: 64,
        height: 64,
    });

    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("RustViewer")
            .with_icon(icon)
            .with_inner_size([1280.0, 800.0])
            .with_min_inner_size([560.0, 380.0])
            .with_drag_and_drop(true),
        renderer: eframe::Renderer::Glow,
        vsync: true,
        ..Default::default()
    };

    eframe::run_native(
        "RustViewer",
        options,
        Box::new(move |cc| Ok(Box::new(RustViewerApp::new(cc, initial_file, preload)))),
    )
}
