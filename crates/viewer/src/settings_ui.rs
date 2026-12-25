//! 設定画面。マウス・表示・Susie プラグインは RGV と同じ。翻訳と OCR の欄を足した。

use std::collections::HashSet;
use std::sync::mpsc::{channel, Receiver};

use eframe::egui::{self, Color32, RichText, TextEdit};
use mtl_core::{api, gemini};

use crate::plugins::Plugins;
use crate::settings::{OcrEngine, Settings, TranslateApi};

/// 内蔵の読み込み部 (id, 表示名, 拡張子)
pub type Builtin = (&'static str, &'static str, &'static [&'static str]);

#[derive(Default)]
pub struct SettingsWindow {
    pub open: bool,
    show_translate_key: bool,
    show_vision_key: bool,
    checking: Option<Receiver<Result<String, String>>>,
    checked: Option<Result<String, String>>,
}

impl SettingsWindow {
    /// 戻り値: プラグインの設定が変わったか
    pub fn show(&mut self, ctx: &egui::Context, s: &mut Settings, plugins: &mut Plugins, builtin: &[Builtin]) -> bool {
        if !self.open {
            return false;
        }
        let mut open = true;
        let mut plugins_changed = false;
        let max_h = (ctx.content_rect().height() - 120.0).max(200.0);
        egui::Window::new("設定").open(&mut open).resizable(false).default_width(560.0).show(ctx, |ui| {
            egui::ScrollArea::vertical().max_height(max_h).min_scrolled_height(max_h).show(ui, |ui| {
                ui.set_width(560.0);
                self.translation(ui, s);
                ui.separator();
                ui.heading("マウス");
                ui.checkbox(&mut s.click_nav, "クリックでページを移る（右開きは右クリック、左開きは左クリックで次）");
                ui.add_enabled_ui(s.click_nav, |ui| ui.checkbox(&mut s.click_reverse, "クリックの向きを反転"));
                ui.checkbox(&mut s.wheel_nav, "ホイールでページを移る（上で次、下で前）");
                ui.add_enabled_ui(s.wheel_nav, |ui| ui.checkbox(&mut s.wheel_reverse, "ホイールの向きを反転"));
                ui.separator();
                ui.heading("表示");
                ui.checkbox(&mut s.aspect_correction, "縦横比補正（昔の機種のドット比に合わせて引き伸ばす）");
                ui.separator();
                ui.heading("Susie プラグイン");
                plugins_changed = plugin_settings(ui, s, plugins, builtin);
            });
        });
        self.open = open;
        plugins_changed
    }

    fn translation(&mut self, ui: &mut egui::Ui, s: &mut Settings) {
        if let Some(r) = self.checking.as_ref().and_then(|rx| rx.try_recv().ok()) {
            self.checking = None;
            self.checked = Some(r);
        }
        ui.heading("翻訳");
        let before = s.translate_api;
        ui.horizontal_wrapped(|ui| {
            for a in TranslateApi::ALL {
                ui.radio_value(&mut s.translate_api, a, a.label());
            }
        });
        let api = s.translate_api;
        if api != before {
            self.checked = None;
            self.checking = None;
        }
        ui.horizontal(|ui| {
            ui.label("APIキー");
            let vision_key = s.vision_key.clone();
            let key = match api {
                TranslateApi::DeepL => &mut s.deepl_key,
                TranslateApi::Google => &mut s.google_key,
                TranslateApi::Gemini => &mut s.gemini_key,
            };
            if ui.add(TextEdit::singleline(key).password(!self.show_translate_key).desired_width(300.0)).changed() {
                self.checked = None;
                self.checking = None;
            }
            ui.toggle_value(&mut self.show_translate_key, "表示");
            let can = !key.trim().is_empty() && self.checking.is_none();
            if ui.add_enabled(can, egui::Button::new("確認")).clicked() {
                let (tx, rx) = channel();
                let (key, model, ctx) = (key.clone(), s.gemini_model.clone(), ui.ctx().clone());
                self.checked = None;
                self.checking = Some(rx);
                std::thread::spawn(move || {
                    let r = match api {
                        TranslateApi::DeepL => api::deepl_usage(&key).map(|(n, max)| format!("使えます（今月 {n} / {max} 文字）")),
                        TranslateApi::Google => api::google_check(api::GOOGLE_ENDPOINT, &key).map(|()| "使えます".to_string()),
                        TranslateApi::Gemini => gemini::check(gemini::ENDPOINT, &key, &model).map(|()| "キーとモデルを確認しました".to_string()),
                    };
                    let _ = tx.send(r);
                    ctx.request_repaint();
                });
            }
            if api == TranslateApi::Google && key.trim().is_empty() && !vision_key.trim().is_empty() && ui.button("Vision のキーを写す").clicked() {
                *key = vision_key;
            }
        });
        if api == TranslateApi::Google {
            ui.label(RichText::new("Google Cloud で Cloud Translation API を有効にしたプロジェクトのキーが要ります。").weak());
        }
        if api == TranslateApi::Gemini {
            ui.horizontal(|ui| {
                let old = s.gemini_model.clone();
                combo(ui, "gemini", "モデル", &mut s.gemini_model, gemini::MODELS.iter().copied());
                if s.gemini_model != old {
                    self.checked = None;
                    self.checking = None;
                }
                ui.hyperlink_to("キーを作る（Google AI Studio）", "https://aistudio.google.com/apikey");
            });
            ui.label(RichText::new("ページの画像とセリフを Google へ送ります。無料枠で送った内容は、Google の製品の改善に使われます。").weak());
        }
        if self.checking.is_some() {
            ui.label("確認中……");
        }
        match &self.checked {
            Some(Ok(t)) => _ = ui.colored_label(Color32::from_rgb(90, 180, 100), t),
            Some(Err(e)) => _ = ui.colored_label(Color32::from_rgb(230, 90, 90), e),
            None => {}
        }
        ui.horizontal(|ui| {
            combo(ui, "source", "翻訳元", &mut s.source_lang, api::SOURCE_LANGS.iter().map(|l| (l.0, l.1)));
            combo(ui, "target", "翻訳先", &mut s.target_lang, api::TARGET_LANGS.iter().copied());
        });
        ui.horizontal(|ui| {
            ui.label("訳文のフォント");
            ui.add(TextEdit::singleline(&mut s.font_family).desired_width(420.0));
        });
        ui.horizontal(|ui| {
            ui.label("元の文字の消し具合");
            ui.add(egui::Slider::new(&mut s.fill_opacity, 0.5..=1.0));
        });

        ui.separator();
        ui.heading("文字認識（OCR）");
        for e in OcrEngine::ALL {
            ui.radio_value(&mut s.ocr_engine, e, e.label());
        }
        match s.ocr_engine {
            OcrEngine::Vision => _ = ui.horizontal(|ui| {
                ui.label("Vision APIキー");
                ui.add(TextEdit::singleline(&mut s.vision_key).password(!self.show_vision_key).desired_width(300.0));
                ui.toggle_value(&mut self.show_vision_key, "表示");
            }),
            OcrEngine::Tesseract => _ = ui.checkbox(&mut s.vertical_ja, "翻訳元が日本語のとき、縦書きも読む"),
        }
        ui.label(RichText::new("キーは、このソフトと同じフォルダの MangaViewer-settings.toml にそのまま保存されます。フォルダごと人に渡すときはご注意ください。").weak());
    }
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
        let dir = s.susie_dir.as_ref().map(|d| d.display().to_string()).unwrap_or_else(|| "（未設定）".into());
        ui.label(format!("フォルダ: {dir}"));
        if ui.button("選ぶ…").clicked() {
            if let Some(d) = rfd::FileDialog::new().pick_folder() {
                s.susie_dir = Some(d);
                changed = true;
            }
        }
        if s.susie_dir.is_some() {
            if ui.button("調べ直す").clicked() {
                changed = true;
            }
            if ui.button("使わない").clicked() {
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
                format!("{} 用の補助プログラムが無いため、{} のプラグインは使えません", bits.label(), bits.label()),
            );
        }
    }
    if s.susie_dir.is_some() && plugins.entries.is_empty() {
        ui.label("このフォルダに .spi / .sph はありません。");
    }

    for e in &plugins.entries {
        let mut on = !s.disabled_plugins.iter().any(|d| d.eq_ignore_ascii_case(&e.file_name));
        let label = format!("{}（{}）", e.file_name, e.bits.map(|b| b.label()).unwrap_or("?"));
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
                ui.label(format!("画像読み込み用ではありません（{}）", info.api));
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
        ui.label("内蔵とプラグインの両方で読める形式（通常は内蔵が先。内蔵で読めなければプラグインへ回ります）");
        for (id, name, _) in overlap {
            let mut first = s.plugin_first_formats.iter().any(|f| f == id);
            if ui.checkbox(&mut first, format!("{name}: プラグインを優先")).changed() {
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
