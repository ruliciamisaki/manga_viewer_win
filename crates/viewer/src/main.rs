#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod book;
mod engine;
mod files;
mod fonts;
mod layer;
mod loader;
mod pdf;
mod plugins;
mod save;
mod settings;
mod settings_ui;
mod thumbs;
mod translate;

use eframe::egui;

pub const APP_NAME: &str = "漫画翻訳ビューア";

fn main() -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title(APP_NAME)
            .with_inner_size([1100.0, 860.0])
            .with_drag_and_drop(true),
        ..Default::default()
    };
    let start: Vec<std::path::PathBuf> = std::env::args_os().skip(1).map(Into::into).collect();
    eframe::run_native(APP_NAME, options, Box::new(move |cc| Ok(Box::new(app::ViewerApp::new(cc, start)))))
}

/// 実行ファイルのあるフォルダ。設定も同梱ファイルもここに置く。
pub fn exe_dir() -> std::path::PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Into::into))
        .unwrap_or_else(|| ".".into())
}
