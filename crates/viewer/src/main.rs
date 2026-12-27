#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod book;
mod engine;
mod files;
mod fonts;
mod icon;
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
use ui_text::Text;

pub const APP_NAME: Text = Text("漫画翻訳ビューア", "Manga Translation Viewer");

fn main() -> eframe::Result {
    // 題名にも使うので、画面を作る前に言語を決める
    let settings = settings::Settings::load();
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title(APP_NAME.get())
            .with_inner_size([1100.0, 860.0])
            .with_drag_and_drop(true)
            // 空にしないと egui の印が付く。本当のアイコンは icon::apply で付ける
            .with_icon(egui::IconData::default()),
        ..Default::default()
    };
    let start: Vec<std::path::PathBuf> = std::env::args_os().skip(1).map(Into::into).collect();
    eframe::run_native(APP_NAME.get(), options, Box::new(move |cc| {
        icon::apply(cc);
        Ok(Box::new(app::ViewerApp::new(cc, settings, start)))
    }))
}

/// 実行ファイルのあるフォルダ。設定も同梱ファイルもここに置く。
pub fn exe_dir() -> std::path::PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Into::into))
        .unwrap_or_else(|| ".".into())
}
