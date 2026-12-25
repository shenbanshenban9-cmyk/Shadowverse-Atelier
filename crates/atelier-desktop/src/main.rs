#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod app;
mod assets;
mod fonts;
mod instance;
mod motion;
mod theme;
mod views;
mod widgets;
mod worker;

use std::{env, path::PathBuf};

fn main() -> eframe::Result {
    let mut args = env::args_os().skip(1);
    let data = match (args.next(), args.next(), args.next()) {
        (None, None, None) => None,
        (Some(flag), Some(path), None) if flag == "--data-dir" && !path.is_empty() => {
            Some(PathBuf::from(path))
        }
        _ => {
            eprintln!("Usage: atelier-desktop [--data-dir <dir>]");
            std::process::exit(2);
        }
    };
    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_inner_size([1240., 820.])
            .with_min_inner_size([820., 570.]),
        ..Default::default()
    };
    eframe::run_native(
        "影之工坊",
        options,
        Box::new(move |cc| Ok(Box::new(app::AtelierApp::new(&cc.egui_ctx, data)?))),
    )
}
