//! 設定。実行ファイルと同じ場所の MangaViewer-settings.toml に保存する（C: のユーザー領域は使わない）。

use std::path::PathBuf;

use mtl_core::order::SortOrder;
use mtl_core::spread::{Binding, PageMode};
use serde::{Deserialize, Serialize};

/// 拡大縮小の方法。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum ScaleMode {
    /// 元のサイズ
    Original,
    /// 横を画面いっぱい
    FitWidth,
    /// 縦を画面いっぱい
    FitHeight,
    /// 長い方を画面いっぱい（全体が収まる）
    #[default]
    FitLonger,
    /// 短い方を画面いっぱい（余白が出ない。はみ出した分はスクロール）
    FitShorter,
}

impl ScaleMode {
    pub const ALL: [ScaleMode; 5] =
        [Self::Original, Self::FitWidth, Self::FitHeight, Self::FitLonger, Self::FitShorter];

    pub fn label(self) -> &'static str {
        match self {
            Self::Original => "元のサイズ",
            Self::FitWidth => "横を画面いっぱい",
            Self::FitHeight => "縦を画面いっぱい",
            Self::FitLonger => "長い方を画面いっぱい",
            Self::FitShorter => "短い方を画面いっぱい",
        }
    }

    /// 表示する倍率。`natural` は等倍の大きさ、`avail` は表示部分の大きさ。
    pub fn scale(self, natural: [f32; 2], avail: [f32; 2]) -> f32 {
        let (x, y) = (avail[0] / natural[0], avail[1] / natural[1]);
        match self {
            Self::Original => 1.0,
            Self::FitWidth => x,
            Self::FitHeight => y,
            Self::FitLonger => x.min(y),
            Self::FitShorter => x.max(y),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum OcrEngine {
    #[default]
    Tesseract,
    Vision,
}

impl OcrEngine {
    pub const ALL: [OcrEngine; 2] = [Self::Tesseract, Self::Vision];

    pub fn label(self) -> &'static str {
        match self {
            Self::Tesseract => "Tesseract.js（無料・PC内で処理）",
            Self::Vision => "Google Cloud Vision（高精度・要APIキー）",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
pub enum TranslateApi {
    #[default]
    DeepL,
    Google,
    Gemini,
}

impl TranslateApi {
    pub const ALL: [TranslateApi; 3] = [Self::DeepL, Self::Google, Self::Gemini];

    pub fn label(self) -> &'static str {
        match self {
            Self::DeepL => "DeepL",
            Self::Google => "Google Cloud Translation（Basic）",
            Self::Gemini => "Gemini（話者に合わせた口調）",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// 左クリック・右クリックで画像を移る
    pub click_nav: bool,
    /// クリックの向きを反転
    pub click_reverse: bool,
    /// ホイールで画像を移る
    pub wheel_nav: bool,
    /// ホイールの向きを反転（上で前、下で次）
    pub wheel_reverse: bool,
    /// 縦横比補正
    pub aspect_correction: bool,
    pub scale_mode: ScaleMode,
    pub page_mode: PageMode,
    pub binding: Binding,
    /// Susie プラグインのフォルダ
    pub susie_dir: Option<PathBuf>,
    /// OFF にした Susie プラグイン（ファイル名）
    pub disabled_plugins: Vec<String>,
    /// 内蔵より Susie プラグインを優先する形式（読み込み部の id）
    pub plugin_first_formats: Vec<String>,

    pub auto_translate: bool,
    pub translate_api: TranslateApi,
    pub deepl_key: String,
    pub google_key: String,
    pub gemini_key: String,
    pub gemini_model: String,
    /// 翻訳元（DeepL のコード。"AUTO" は自動判別）
    pub source_lang: String,
    pub target_lang: String,
    pub ocr_engine: OcrEngine,
    pub vision_key: String,
    /// 日本語の縦書きも読む（Tesseract）
    pub vertical_ja: bool,
    pub font_family: String,
    /// 元の文字を消す塗りの不透明度
    pub fill_opacity: f32,

    // TOML では表（テーブル）を最後に置く必要がある
    pub sort: SortOrder,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            click_nav: true,
            click_reverse: false,
            wheel_nav: true,
            wheel_reverse: false,
            aspect_correction: true,
            scale_mode: ScaleMode::default(),
            page_mode: PageMode::default(),
            binding: Binding::default(),
            susie_dir: None,
            disabled_plugins: Vec::new(),
            plugin_first_formats: Vec::new(),
            auto_translate: false,
            translate_api: TranslateApi::default(),
            deepl_key: String::new(),
            google_key: String::new(),
            gemini_key: String::new(),
            gemini_model: mtl_core::gemini::MODELS[0].0.into(),
            source_lang: "EN".into(),
            target_lang: "JA".into(),
            ocr_engine: OcrEngine::default(),
            vision_key: String::new(),
            vertical_ja: true,
            font_family: "\"Yu Gothic UI\", \"Meiryo\", \"Segoe UI\", sans-serif".into(),
            fill_opacity: 1.0,
            sort: SortOrder::default(),
        }
    }
}

impl Settings {
    /// 選んでいる翻訳 API のキー
    pub fn translate_key(&self) -> &str {
        match self.translate_api {
            TranslateApi::DeepL => &self.deepl_key,
            TranslateApi::Google => &self.google_key,
            TranslateApi::Gemini => &self.gemini_key,
        }
    }

    fn path() -> PathBuf {
        crate::exe_dir().join("MangaViewer-settings.toml")
    }

    pub fn load() -> Self {
        std::fs::read_to_string(Self::path())
            .ok()
            .and_then(|s| toml::from_str(&s).ok())
            .unwrap_or_default()
    }

    /// 保存する。書けなければ理由を返す（書き込み禁止の場所に置かれた場合など）。
    pub fn save(&self) -> Result<(), String> {
        let s = toml::to_string_pretty(self).map_err(|e| e.to_string())?;
        std::fs::write(Self::path(), s).map_err(|e| format!("設定を保存できません（{}）: {e}", Self::path().display()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn toml_round_trip_and_missing_fields() {
        let s = Settings { deepl_key: "k:fx".into(), binding: Binding::Left, ..Default::default() };
        let text = toml::to_string_pretty(&s).unwrap();
        assert_eq!(toml::from_str::<Settings>(&text).unwrap(), s);
        assert_eq!(toml::from_str::<Settings>("click_nav = false").unwrap().target_lang, "JA");
    }

    #[test]
    fn scales() {
        let (n, a) = ([100.0, 200.0], [300.0, 300.0]);
        let s: Vec<f32> = ScaleMode::ALL.iter().map(|m| m.scale(n, a)).collect();
        assert_eq!(s, [1.0, 3.0, 1.5, 1.5, 3.0]);
    }
}
