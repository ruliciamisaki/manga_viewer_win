//! 設定。実行ファイルと同じ場所の MangaViewer-settings.toml に保存する（C: のユーザー領域は使わない）。

use std::path::PathBuf;

use mtl_core::order::SortOrder;
use mtl_core::spread::{Binding, PageMode};
use serde::{Deserialize, Serialize};
use ui_text::{t, tf};

/// 画面の言語。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum UiLanguage {
    /// Windows の表示言語が日本語なら日本語、それ以外は英語
    #[default]
    Auto,
    Japanese,
    English,
}

impl UiLanguage {
    pub const ALL: [UiLanguage; 3] = [Self::Auto, Self::Japanese, Self::English];

    /// 言語の名前は、読めない言語の画面からでも戻せるように、その言語で書く
    pub fn label(self) -> &'static str {
        match self {
            Self::Auto => t("Windows に合わせる", "Same as Windows"),
            Self::Japanese => "日本語",
            Self::English => "English",
        }
    }

    /// 以後の画面の文言を、この言語にする。
    pub fn apply(self) {
        ui_text::set_english(match self {
            Self::Auto => !system_is_japanese(),
            Self::Japanese => false,
            Self::English => true,
        });
    }
}

#[cfg(windows)]
fn system_is_japanese() -> bool {
    const LANG_JAPANESE: u16 = 0x11;
    // 下位 10 ビットが言語、上位は地域
    // SAFETY: 引数の無い、値を返すだけの関数
    unsafe { windows::Win32::Globalization::GetUserDefaultUILanguage() & 0x3ff == LANG_JAPANESE }
}
#[cfg(not(windows))]
fn system_is_japanese() -> bool {
    std::env::var("LANG").is_ok_and(|l| l.starts_with("ja"))
}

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
            Self::Original => t("元のサイズ", "Actual size"),
            Self::FitWidth => t("横を画面いっぱい", "Fit width"),
            Self::FitHeight => t("縦を画面いっぱい", "Fit height"),
            Self::FitLonger => t("長い方を画面いっぱい", "Fit whole page"),
            Self::FitShorter => t("短い方を画面いっぱい", "Fill window"),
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
            Self::Tesseract => t("Tesseract.js（無料・PC内で処理）", "Tesseract.js (free, runs on this PC)"),
            Self::Vision => t("Google Cloud Vision（高精度・要APIキー）", "Google Cloud Vision (more accurate, needs an API key)"),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
pub enum TranslateApi {
    #[default]
    DeepL,
    Google,
    Gemini,
    OpenAi,
    Claude,
}

impl TranslateApi {
    /// 文ごとに訳すもの
    pub const PLAIN: [TranslateApi; 2] = [Self::DeepL, Self::Google];
    /// 話者識別翻訳（ページの画像を見て、話している人物に口調を合わせる）
    pub const SPEAKER: [TranslateApi; 3] = [Self::Gemini, Self::OpenAi, Self::Claude];

    pub fn is_speaker(self) -> bool {
        Self::SPEAKER.contains(&self)
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::DeepL => "DeepL",
            Self::Google => t("Google Cloud Translation（Basic）", "Google Cloud Translation (Basic)"),
            Self::Gemini => "Gemini",
            Self::OpenAi => t("OpenAI（ChatGPT）", "OpenAI (ChatGPT)"),
            Self::Claude => "Claude",
        }
    }
}

/// ファイル一覧の表示形式。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum FileView {
    /// 大きなサムネイルの下にファイル名
    #[default]
    Thumbnails,
    /// 小さなサムネイルの右にファイル名
    List,
    /// ファイル名のみ
    Names,
}

impl FileView {
    pub const ALL: [FileView; 3] = [Self::Thumbnails, Self::List, Self::Names];

    pub fn label(self) -> &'static str {
        match self {
            Self::Thumbnails => t("サムネイル表示", "Thumbnails"),
            Self::List => t("一覧表示", "List"),
            Self::Names => t("ファイル名表示", "Names only"),
        }
    }
}

/// 翻訳済画像を一括保存するときの形式。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum BulkFormat {
    /// 元の画像と同じ（保存できない形式なら PNG）
    #[default]
    Same,
    Png,
    Jpeg,
}

impl BulkFormat {
    pub const ALL: [BulkFormat; 3] = [Self::Same, Self::Png, Self::Jpeg];

    pub fn label(self) -> &'static str {
        match self {
            Self::Same => t("元と同じ", "Same as original"),
            Self::Png => "PNG",
            Self::Jpeg => "JPEG",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub ui_language: UiLanguage,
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
    pub openai_key: String,
    pub openai_model: String,
    pub claude_key: String,
    pub claude_model: String,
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

    /// ファイル一覧を開いておく
    pub show_files: bool,
    pub file_view: FileView,
    pub files_width: f32,
    /// サムネイルを PC に残しておく量の上限（MB）。0 なら残さない
    pub thumb_cache_mb: u32,
    /// 翻訳済画像の名前の後ろに付ける文字
    pub save_suffix: String,
    pub bulk_format: BulkFormat,

    // TOML では表（テーブル）を最後に置く必要がある
    pub sort: SortOrder,
}

impl Default for Settings {
    fn default() -> Self {
        // 初めて起動したとき、英語の画面なら日本語から英語への翻訳にしておく
        let (source, target) = if ui_text::english() { ("JA", "EN-US") } else { ("EN", "JA") };
        Self {
            ui_language: UiLanguage::default(),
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
            openai_key: String::new(),
            openai_model: mtl_core::openai::MODELS[0].0.into(),
            claude_key: String::new(),
            claude_model: mtl_core::claude::MODELS[0].0.into(),
            source_lang: source.into(),
            target_lang: target.into(),
            ocr_engine: OcrEngine::default(),
            vision_key: String::new(),
            vertical_ja: true,
            font_family: "\"Yu Gothic UI\", \"Meiryo\", \"Segoe UI\", sans-serif".into(),
            fill_opacity: 1.0,
            show_files: true,
            file_view: FileView::default(),
            files_width: 230.0,
            thumb_cache_mb: 300,
            save_suffix: t("_翻訳", "_translated").into(),
            bulk_format: BulkFormat::default(),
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
            TranslateApi::OpenAi => &self.openai_key,
            TranslateApi::Claude => &self.claude_key,
        }
    }

    pub fn translate_key_mut(&mut self) -> &mut String {
        match self.translate_api {
            TranslateApi::DeepL => &mut self.deepl_key,
            TranslateApi::Google => &mut self.google_key,
            TranslateApi::Gemini => &mut self.gemini_key,
            TranslateApi::OpenAi => &mut self.openai_key,
            TranslateApi::Claude => &mut self.claude_key,
        }
    }

    /// 話者識別翻訳で選んでいるモデル。ほかの翻訳では空
    pub fn model(&self) -> &str {
        match self.translate_api {
            TranslateApi::Gemini => &self.gemini_model,
            TranslateApi::OpenAi => &self.openai_model,
            TranslateApi::Claude => &self.claude_model,
            _ => "",
        }
    }

    fn path() -> PathBuf {
        crate::exe_dir().join("MangaViewer-settings.toml")
    }

    /// 読み込んで、画面の言語も合わせる。
    pub fn load() -> Self {
        // 初期値は画面の言語で決まるので、先に Windows の言語にしておく
        UiLanguage::Auto.apply();
        let s = Self::read();
        s.ui_language.apply();
        s
    }

    fn read() -> Self {
        let Ok(text) = std::fs::read_to_string(Self::path()) else { return Self::default() };
        toml::from_str(&text).unwrap_or_else(|_| {
            // 読めない設定（新しい版で保存したものなど）を上書きして、APIキーまで失わないように控えを取る
            let _ = std::fs::copy(Self::path(), crate::exe_dir().join("MangaViewer-settings.bak.toml"));
            Self::default()
        })
    }

    /// 保存する。書けなければ理由を返す（書き込み禁止の場所に置かれた場合など）。
    pub fn save(&self) -> Result<(), String> {
        let s = toml::to_string_pretty(self).map_err(|e| e.to_string())?;
        std::fs::write(Self::path(), s).map_err(|e| tf!("設定を保存できません（{}）: {e}", "Could not save the settings ({}): {e}", Self::path().display()))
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
        let old = toml::from_str::<Settings>("click_nav = false").unwrap();
        assert_eq!((old.target_lang.as_str(), old.ui_language), ("JA", UiLanguage::Auto));
    }

    #[test]
    fn scales() {
        let (n, a) = ([100.0, 200.0], [300.0, 300.0]);
        let s: Vec<f32> = ScaleMode::ALL.iter().map(|m| m.scale(n, a)).collect();
        assert_eq!(s, [1.0, 3.0, 1.5, 1.5, 3.0]);
    }
}
