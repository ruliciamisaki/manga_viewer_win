//! 設定画面。翻訳・OCR・マウス・表示・Susie プラグイン。

use std::collections::HashSet;
use std::sync::mpsc::{channel, Receiver};

use eframe::egui::{self, Color32, RichText, TextEdit};
use mtl_core::{api, claude, gemini, openai};

use crate::plugins::Plugins;
use crate::settings::{OcrEngine, Settings, TranslateApi, UiLanguage};
use crate::thumbs::Thumbs;
use ui_text::{t, tf, Text};

/// 内蔵の読み込み部 (id, 表示名, 拡張子)
pub type Builtin = (&'static str, &'static str, &'static [&'static str]);

/// 設定の見出し。
#[derive(Clone, Copy, PartialEq, Eq, Default)]
enum Tab {
    #[default]
    Translation,
    Ocr,
    View,
    Files,
    Plugins,
}

impl Tab {
    const ALL: [(Tab, Text); 5] = [
        (Self::Translation, Text("翻訳", "Translation")),
        (Self::Ocr, Text("文字認識", "Text recognition")),
        (Self::View, Text("表示と操作", "View and controls")),
        (Self::Files, Text("ファイル一覧", "File list")),
        (Self::Plugins, Text("Susie プラグイン", "Susie plug-ins")),
    ];
}

#[derive(Default)]
pub struct SettingsWindow {
    pub open: bool,
    tab: Tab,
    show_translate_key: bool,
    show_vision_key: bool,
    checking: Option<Receiver<Result<String, String>>>,
    checked: Option<Result<String, String>>,
    /// 入力中のサムネイルの上限。決まるまで設定に反映しない（途中の小さな値で消してしまわないように）
    cache_mb: Option<u32>,
}

impl SettingsWindow {
    /// 戻り値: プラグインの設定が変わったか
    pub fn show(&mut self, ctx: &egui::Context, s: &mut Settings, plugins: &mut Plugins, builtin: &[Builtin], thumbs: &Thumbs) -> bool {
        if !self.open {
            return false;
        }
        let mut open = true;
        let mut plugins_changed = false;
        let max_h = (ctx.content_rect().height() - 160.0).clamp(200.0, 460.0);
        egui::Window::new(t("設定", "Settings")).id(egui::Id::unique("settings")).open(&mut open).resizable(false).default_width(560.0).show(ctx, |ui| {
            ui.horizontal(|ui| {
                for (tab, name) in Tab::ALL {
                    ui.selectable_value(&mut self.tab, tab, name.get());
                }
            });
            ui.separator();
            egui::ScrollArea::vertical().id_salt(self.tab as u8).max_height(max_h).min_scrolled_height(max_h).show(ui, |ui| {
                ui.set_width(560.0);
                // どの見出しでも、ウインドウの大きさを変えない
                ui.set_min_height(max_h);
                match self.tab {
                    Tab::Translation => self.translation(ui, s),
                    Tab::Ocr => self.ocr(ui, s),
                    Tab::View => view(ui, s),
                    Tab::Files => self.files(ui, s, thumbs),
                    Tab::Plugins => plugins_changed = plugin_settings(ui, s, plugins, builtin),
                }
            });
        });
        self.open = open;
        plugins_changed
    }

    fn forget_check(&mut self) {
        self.checked = None;
        self.checking = None;
    }

    fn translation(&mut self, ui: &mut egui::Ui, s: &mut Settings) {
        if let Some(r) = self.checking.as_ref().and_then(|rx| rx.try_recv().ok()) {
            self.checking = None;
            self.checked = Some(r);
        }
        let before = (s.translate_api, s.model().to_string());

        ui.heading(t("翻訳の方式", "Translation method"));
        let mut speaker = s.translate_api.is_speaker();
        ui.radio_value(&mut speaker, false, t("通常の翻訳（文ごとに訳す）", "Standard translation (sentence by sentence)"));
        ui.radio_value(&mut speaker, true, t("話者識別翻訳（AI がページを見て、話している人物に口調を合わせる）", "Speaker-aware translation (AI looks at the page and matches each speaker's voice)"));
        let services: &[TranslateApi] = if speaker { &TranslateApi::SPEAKER } else { &TranslateApi::PLAIN };
        if speaker != s.translate_api.is_speaker() {
            // キーの入っているものがあれば、それにする
            let ready = services.iter().copied().find(|a| !Settings { translate_api: *a, ..s.clone() }.translate_key().trim().is_empty());
            s.translate_api = ready.unwrap_or(services[0]);
        }
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.label(t("サービス", "Service"));
            for a in services {
                ui.radio_value(&mut s.translate_api, *a, a.label());
            }
        });
        let api = s.translate_api;
        match api {
            TranslateApi::Gemini => model(ui, &mut s.gemini_model, &gemini::MODELS),
            TranslateApi::OpenAi => model(ui, &mut s.openai_model, &openai::MODELS),
            TranslateApi::Claude => model(ui, &mut s.claude_model, &claude::MODELS),
            _ => {}
        }
        if (api, s.model()) != (before.0, &before.1) {
            self.forget_check();
        }
        self.key(ui, s);
        let note = match api {
            TranslateApi::DeepL => "",
            TranslateApi::Google => t("Google Cloud で Cloud Translation API を有効にしたプロジェクトのキーが要ります。", "Needs a key from a Google Cloud project with the Cloud Translation API enabled."),
            TranslateApi::Gemini => t("ページの画像とセリフを Google へ送ります。無料枠で送った内容は、Google の製品の改善に使われます。", "Sends the page image and its text to Google. Content sent on the free tier is used to improve Google's products."),
            TranslateApi::OpenAi => t("ページの画像とセリフを OpenAI へ送ります。使った分だけ料金がかかります（ChatGPT の月額契約とは別です）。", "Sends the page image and its text to OpenAI. You pay for what you use (separate from a ChatGPT subscription)."),
            TranslateApi::Claude => t("ページの画像とセリフを Anthropic へ送ります。使った分だけ料金がかかります（Claude の月額契約とは別です）。", "Sends the page image and its text to Anthropic. You pay for what you use (separate from a Claude subscription)."),
        };
        if !note.is_empty() {
            ui.label(RichText::new(note).weak());
        }
        ui.separator();

        ui.heading(t("言語", "Languages"));
        ui.horizontal(|ui| {
            combo(ui, "source", t("翻訳元", "From"), &mut s.source_lang, api::SOURCE_LANGS.iter().map(|l| (l.0, l.1.get())));
            combo(ui, "target", t("翻訳先", "To"), &mut s.target_lang, api::TARGET_LANGS.iter().map(|l| (l.0, l.1.get())));
        });
        ui.separator();

        ui.heading(t("訳文の見た目", "Appearance of the translation"));
        ui.horizontal(|ui| {
            ui.label(t("フォント", "Font"));
            ui.add(TextEdit::singleline(&mut s.font_family).desired_width(420.0));
        });
        ui.horizontal(|ui| {
            ui.label(t("元の文字の消し具合", "How strongly to cover the original text"));
            ui.add(egui::Slider::new(&mut s.fill_opacity, 0.5..=1.0));
        });
        ui.separator();
        key_warning(ui);
    }

    /// API キーの欄と、その確認。
    fn key(&mut self, ui: &mut egui::Ui, s: &mut Settings) {
        let api = s.translate_api;
        ui.horizontal(|ui| {
            ui.label(t("APIキー", "API key"));
            let (vision_key, model) = (s.vision_key.clone(), s.model().to_string());
            let key = s.translate_key_mut();
            if ui.add(TextEdit::singleline(key).password(!self.show_translate_key).desired_width(300.0)).changed() {
                self.forget_check();
            }
            ui.toggle_value(&mut self.show_translate_key, t("表示", "Show"));
            let can = !key.trim().is_empty() && self.checking.is_none();
            if ui.add_enabled(can, egui::Button::new(t("確認", "Check"))).clicked() {
                let (tx, rx) = channel();
                let (key, ctx) = (key.clone(), ui.ctx().clone());
                self.checked = None;
                self.checking = Some(rx);
                std::thread::spawn(move || {
                    let ready = |()| t("キーとモデルを確認しました", "The key and model work").to_string();
                    let r = match api {
                        TranslateApi::DeepL => api::deepl_usage(&key).map(|(n, max)| tf!("使えます（今月 {n} / {max} 文字）", "The key works ({n} / {max} characters used this month)")),
                        TranslateApi::Google => api::google_check(api::GOOGLE_ENDPOINT, &key).map(|()| t("使えます", "The key works").to_string()),
                        TranslateApi::Gemini => gemini::check(gemini::ENDPOINT, &key, &model).map(ready),
                        TranslateApi::OpenAi => openai::check(openai::ENDPOINT, &key, &model).map(ready),
                        TranslateApi::Claude => claude::check(claude::ENDPOINT, &key, &model).map(ready),
                    };
                    let _ = tx.send(r);
                    ctx.request_repaint();
                });
            }
            if api == TranslateApi::Google && key.trim().is_empty() && !vision_key.trim().is_empty() && ui.button(t("Vision のキーを写す", "Copy the Vision key")).clicked() {
                *key = vision_key;
            }
            let page = match api {
                TranslateApi::Gemini => "https://aistudio.google.com/apikey",
                TranslateApi::OpenAi => "https://platform.openai.com/api-keys",
                TranslateApi::Claude => "https://platform.claude.com/settings/keys",
                _ => return,
            };
            ui.hyperlink_to(t("キーを作る", "Get a key"), page).on_hover_text(page);
        });
        if self.checking.is_some() {
            ui.label(t("確認中……", "Checking..."));
        }
        match &self.checked {
            Some(Ok(t)) => _ = ui.colored_label(Color32::from_rgb(90, 180, 100), t),
            Some(Err(e)) => _ = ui.colored_label(Color32::from_rgb(230, 90, 90), e),
            None => {}
        }
    }

    fn ocr(&mut self, ui: &mut egui::Ui, s: &mut Settings) {
        ui.heading(t("文字認識（OCR）", "Text recognition (OCR)"));
        for e in OcrEngine::ALL {
            ui.radio_value(&mut s.ocr_engine, e, e.label());
        }
        ui.add_space(6.0);
        match s.ocr_engine {
            OcrEngine::Vision => {
                ui.horizontal(|ui| {
                    ui.label(t("Vision APIキー", "Vision API key"));
                    ui.add(TextEdit::singleline(&mut s.vision_key).password(!self.show_vision_key).desired_width(300.0));
                    ui.toggle_value(&mut self.show_vision_key, t("表示", "Show"));
                });
                ui.separator();
                key_warning(ui);
            }
            OcrEngine::Tesseract => _ = ui.checkbox(&mut s.vertical_ja, t("翻訳元が日本語のとき、縦書きも読む", "Also read vertical text when translating from Japanese")),
        }
    }

    fn files(&mut self, ui: &mut egui::Ui, s: &mut Settings, thumbs: &Thumbs) {
        ui.heading(t("サムネイルのキャッシュ", "Thumbnail cache"));
        ui.label(t("一度作ったサムネイルを PC に残しておき、次からすぐに表示します。", "Keeps thumbnails on this PC so they appear right away next time."));
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.label(t("残しておく量の上限", "Maximum size"));
            let mb = self.cache_mb.get_or_insert(s.thumb_cache_mb);
            let r = ui.add(egui::DragValue::new(mb).range(0..=10_000).speed(5).suffix(" MB"));
            if !r.dragged() && !r.has_focus() {
                s.thumb_cache_mb = *mb;
                self.cache_mb = None;
            }
            ui.weak(t("（0 にすると残しません）", "(0 keeps nothing)"));
        });
        ui.horizontal(|ui| {
            let used = thumbs.cached_bytes();
            ui.label(tf!("今の量: {:.1} MB", "Current size: {:.1} MB", used as f64 / (1024.0 * 1024.0)));
            if ui.add_enabled(used > 0, egui::Button::new(t("キャッシュを削除", "Clear cache"))).clicked() {
                thumbs.clear_cache();
                ui.ctx().request_repaint_after(std::time::Duration::from_millis(300));
            }
        });
        ui.label(RichText::new(t("上限を超えると、長く見ていないものから消えます。置き場所は、このソフトと同じフォルダの thumbnail-cache です。", "When the limit is exceeded, the thumbnails you have not viewed for the longest time are removed first. They are kept in the thumbnail-cache folder next to this program.")).weak());
    }
}

fn view(ui: &mut egui::Ui, s: &mut Settings) {
    // 読めない言語になっていても見つけられるように、両方の言語で書く
    ui.heading("表示言語 / Language");
    ui.horizontal(|ui| {
        for l in UiLanguage::ALL {
            ui.radio_value(&mut s.ui_language, l, l.label());
        }
    });
    ui.separator();
    ui.heading(t("表示", "View"));
    ui.checkbox(&mut s.aspect_correction, t("縦横比補正（昔の機種のドット比に合わせて引き伸ばす）", "Aspect ratio correction (stretch images to match the pixel shape of old computers)"));
    ui.separator();
    ui.heading(t("マウス", "Mouse"));
    ui.checkbox(&mut s.click_nav, t("クリックでページを移る（右開きは右クリック、左開きは左クリックで次）", "Turn pages by clicking (next page: right click for right-to-left books, left click for left-to-right)"));
    ui.add_enabled_ui(s.click_nav, |ui| ui.checkbox(&mut s.click_reverse, t("クリックの向きを反転", "Reverse the click direction")));
    ui.checkbox(&mut s.wheel_nav, t("ホイールでページを移る（上で次、下で前）", "Turn pages with the wheel (up for next, down for previous)"));
    ui.add_enabled_ui(s.wheel_nav, |ui| ui.checkbox(&mut s.wheel_reverse, t("ホイールの向きを反転", "Reverse the wheel direction")));
}

fn model(ui: &mut egui::Ui, value: &mut String, list: &'static [(&'static str, Text)]) {
    ui.horizontal(|ui| combo(ui, "model", t("モデル", "Model"), value, list.iter().map(|m| (m.0, m.1.get()))));
}

fn key_warning(ui: &mut egui::Ui) {
    ui.label(RichText::new(t("キーは、このソフトと同じフォルダの MangaViewer-settings.toml にそのまま保存されます。フォルダごと人に渡すときはご注意ください。", "Keys are saved as plain text in MangaViewer-settings.toml next to this program. Be careful when you give the whole folder to someone else.")).weak());
}

fn combo(ui: &mut egui::Ui, id: &str, label: &str, value: &mut String, list: impl Iterator<Item = (&'static str, &'static str)> + Clone) {
    ui.label(label);
    let shown = list.clone().find(|(c, _)| c == value).map_or(value.as_str(), |(_, l)| l).to_string();
    egui::ComboBox::from_id_salt(id).selected_text(shown).show_ui(ui, |ui| {
        for (code, name) in list {
            ui.selectable_value(value, code.to_string(), name);
        }
    });
}

/// Susie プラグイン欄。変えたら true。
fn plugin_settings(ui: &mut egui::Ui, s: &mut Settings, plugins: &mut Plugins, builtin: &[Builtin]) -> bool {
    let mut changed = false;
    ui.horizontal(|ui| {
        let dir = s.susie_dir.as_ref().map(|d| d.display().to_string()).unwrap_or_else(|| t("（未設定）", "(not set)").into());
        ui.label(tf!("フォルダ: {dir}", "Folder: {dir}"));
        if ui.button(t("選ぶ…", "Choose...")).clicked() {
            if let Some(d) = rfd::FileDialog::new().pick_folder() {
                s.susie_dir = Some(d);
                changed = true;
            }
        }
        if s.susie_dir.is_some() {
            if ui.button(t("調べ直す", "Rescan")).clicked() {
                changed = true;
            }
            if ui.button(t("使わない", "Stop using")).clicked() {
                s.susie_dir = None;
                changed = true;
            }
        }
    });
    if changed {
        plugins.rescan(s.susie_dir.as_deref());
    }
    for bits in [rgv_susie::Bits::X86, rgv_susie::Bits::X64] {
        let needed = plugins.entries.iter().any(|e| e.bits == Some(bits));
        if needed && !plugins.host.has_helper(bits) {
            ui.colored_label(
                Color32::from_rgb(230, 120, 60),
                tf!("{} 用の補助プログラムが無いため、{} のプラグインは使えません", "The {} helper program is missing, so {} plug-ins cannot be used", bits.label(), bits.label()),
            );
        }
    }
    if s.susie_dir.is_some() && plugins.entries.is_empty() {
        ui.label(t("このフォルダに .spi / .sph はありません。", "There are no .spi / .sph files in this folder."));
    }

    for e in &plugins.entries {
        let mut on = !s.disabled_plugins.iter().any(|d| d.eq_ignore_ascii_case(&e.file_name));
        let label = tf!("{}（{}）", "{} ({})", e.file_name, e.bits.map(|b| b.label()).unwrap_or("?"));
        ui.horizontal(|ui| match &e.info {
            Ok(info) if e.is_image_plugin() => {
                if ui.checkbox(&mut on, label).changed() {
                    if on {
                        s.disabled_plugins.retain(|d| !d.eq_ignore_ascii_case(&e.file_name));
                    } else {
                        s.disabled_plugins.push(e.file_name.clone());
                    }
                    changed = true;
                }
                ui.label(RichText::new(info.extensions().join(" ")).weak()).on_hover_text(&info.about);
            }
            Ok(info) => {
                ui.add_enabled(false, egui::Checkbox::new(&mut false, label));
                ui.label(tf!("画像読み込み用ではありません（{}）", "Not an image-loading plug-in ({})", info.api));
            }
            Err(why) => {
                ui.add_enabled(false, egui::Checkbox::new(&mut false, label));
                ui.colored_label(Color32::from_rgb(230, 90, 90), why);
            }
        });
    }

    // 内蔵と重なる形式の優先順位
    let plugin_exts: HashSet<String> = plugins
        .entries
        .iter()
        .filter(|e| !s.disabled_plugins.iter().any(|d| d.eq_ignore_ascii_case(&e.file_name)))
        .filter_map(|e| e.info.as_ref().ok().filter(|_| e.is_image_plugin()))
        .flat_map(|i| i.extensions())
        .collect();
    let overlap: Vec<_> = builtin.iter().filter(|(_, _, exts)| exts.iter().any(|x| plugin_exts.contains(*x))).collect();
    if !overlap.is_empty() {
        ui.separator();
        ui.label(t("内蔵とプラグインの両方で読める形式（通常は内蔵が先。内蔵で読めなければプラグインへ回ります）", "Formats that both the built-in loader and a plug-in can read (the built-in loader goes first by default, and the plug-in is used if it fails)"));
        for (id, name, _) in overlap {
            let mut first = s.plugin_first_formats.iter().any(|f| f == id);
            if ui.checkbox(&mut first, tf!("{name}: プラグインを優先", "{name}: use the plug-in first")).changed() {
                if first {
                    s.plugin_first_formats.push(id.to_string());
                } else {
                    s.plugin_first_formats.retain(|f| f != id);
                }
                changed = true;
            }
        }
    }
    changed
}
