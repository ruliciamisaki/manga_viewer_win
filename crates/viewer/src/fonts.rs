//! 日本語を表示するため、OS の日本語フォントを読み込む。

use std::sync::Arc;

use eframe::egui::{self, FontData, FontDefinitions, FontFamily};

/// 探すフォント（ファイル, TTC 内の番号）。見つかった最初のものを使う。
const CANDIDATES: &[(&str, u32)] = &[
    // Windows
    ("C:\\Windows\\Fonts\\YuGothM.ttc", 0),
    ("C:\\Windows\\Fonts\\meiryo.ttc", 0),
    ("C:\\Windows\\Fonts\\msgothic.ttc", 0),
    // Linux（開発時の確認用）
    ("/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc", 0),
    ("/usr/share/fonts/truetype/wqy/wqy-zenhei.ttc", 0),
];

pub fn install(ctx: &egui::Context) {
    let windir_fonts = std::env::var("WINDIR").ok().map(|w| format!("{w}\\Fonts\\"));
    let mut fonts = FontDefinitions::default();
    for &(path, index) in CANDIDATES {
        let path = match (&windir_fonts, path.strip_prefix("C:\\Windows\\Fonts\\")) {
            (Some(dir), Some(file)) => format!("{dir}{file}"),
            _ => path.to_string(),
        };
        if let Ok(bytes) = std::fs::read(&path) {
            let mut data = FontData::from_owned(bytes);
            data.index = index;
            fonts.font_data.insert("jp".into(), Arc::new(data));
            for family in [FontFamily::Proportional, FontFamily::Monospace] {
                fonts.families.entry(family).or_default().push("jp".into());
            }
            break;
        }
    }
    ctx.set_fonts(fonts);
}
