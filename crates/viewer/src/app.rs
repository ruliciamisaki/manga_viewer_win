//! 画面。画像の表示とページ送り、見開き表示、翻訳の重ね描き。

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver};
use std::sync::Arc;
use std::time::{Duration, Instant};

use eframe::egui::{self, Color32, Key, Rect, Sense, Vec2};
use mtl_core::order::SortOrder;
use mtl_core::spread::{self, Binding, MouseButton, PageMode, Turn, View};
use rgv_core::{Decoded, RgbaImage};
use rgv_formats::save::{ImageStats, SaveFormat};

use crate::book::{self, Book, Container, Page, PageSource, Place, ARCHIVE_EXTS};
use crate::files::{self, FileList};
use crate::layer::Layer;
use crate::loader::{Decoders, Loader, Request};
use crate::plugins::{self, Plugins};
use crate::save;
use crate::settings::{BulkFormat, OcrEngine, ScaleMode, Settings};
use crate::settings_ui::{Builtin, SettingsWindow};
use crate::thumbs::Thumbs;
use crate::translate::{self, Input, Translator};
use crate::APP_NAME;
use ui_text::{t, tf};

/// ダブルクリックを待つ時間。これを過ぎたら 1 回のクリックとして扱う。
const DOUBLE_CLICK_WAIT: Duration = Duration::from_millis(300);
/// ホイールで 1 枚移るのに要るスクロール量（ポイント）。
const WHEEL_STEP: f32 = 40.0;
/// 前後何ページ分の画像を覚えておくか。先読みは次の 1 画面分。
const KEEP: usize = 4;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Nav {
    First,
    Prev,
    Next,
    Last,
}

/// 読み込んだページ。
struct Shown {
    /// 縦横比・コメントなど。画素は `image` に移してあるので空
    decoded: Decoded,
    image: Arc<RgbaImage>,
    layer: Layer,
}

/// 翻訳の結果。
enum Overlay {
    /// 文字が見つからなかった
    Empty,
    /// 重ねる画像。テクスチャは表示するときに作り、遠いページのものは捨てる
    Text { png: Vec<u8>, layer: Option<Layer> },
    Failed(String),
}

struct SaveDialog {
    stats: ImageStats,
    format: SaveFormat,
}

/// 翻訳済画像を一括保存する前の確認。
struct BulkDialog {
    items: Vec<save::Item>,
    /// 選ばれているが、訳文が無いもの
    untranslated: usize,
    /// 保存先。None なら元の画像と同じ場所
    dir: Option<PathBuf>,
    overwrite: bool,
}

struct BulkJob {
    rx: Receiver<save::Event>,
    done: usize,
    total: usize,
}

pub struct ViewerApp {
    settings: Settings,
    saved: Settings,
    loader: Loader,
    decoders: Decoders,
    extensions: HashSet<String>,
    opening: Option<Receiver<Result<Book, String>>>,
    files: FileList,
    thumbs: Thumbs,
    /// ファイル一覧の画面上の位置。ここへのドロップは受け付けない
    files_rect: Option<Rect>,
    focused: bool,
    book: Option<Book>,
    book_id: u64,
    /// 今のページ（組の先頭とは限らない）
    current: usize,
    /// 画面に出ている組。次の組の読み込みが済むまでは前の組を出しておく
    displayed: Option<View>,
    images: HashMap<PageSource, Result<Shown, String>>,

    translator: Translator,
    overlays: HashMap<PageSource, Overlay>,
    /// 表示中のページがそろったら翻訳を始める。Some(true) はボタンによるもの
    want_translate: Option<bool>,
    show_original: bool,

    reset_scroll: bool,
    notice: Option<String>,
    pending_click: Option<(Nav, Instant)>,
    wheel_acc: f32,
    settings_window: SettingsWindow,
    show_about: bool,
    save_dialog: Option<SaveDialog>,
    bulk_dialog: Option<BulkDialog>,
    bulk_job: Option<BulkJob>,
    last_title: String,
    plugins: Plugins,
    /// 内蔵の読み込み部 (id, 表示名, 拡張子)。設定画面の優先順位に使う。
    builtin: Vec<Builtin>,
}

impl ViewerApp {
    pub fn new(cc: &eframe::CreationContext<'_>, settings: Settings, start: Vec<PathBuf>) -> Self {
        crate::fonts::install(&cc.egui_ctx);
        let builtin = plugins::builtin_registry().decoders().map(|d| (d.id(), d.name(), d.extensions())).collect();
        let mut app = Self {
            files: FileList::default(),
            thumbs: Thumbs::new(&cc.egui_ctx, settings.thumb_cache_mb),
            files_rect: None,
            focused: true,
            decoders: Decoders::default(),
            saved: settings.clone(),
            settings,
            loader: Loader::new(&cc.egui_ctx),
            extensions: HashSet::new(),
            opening: None,
            book: None,
            book_id: 0,
            current: 0,
            displayed: None,
            images: HashMap::new(),
            translator: Translator::new(),
            overlays: HashMap::new(),
            want_translate: None,
            show_original: false,
            reset_scroll: true,
            notice: None,
            pending_click: None,
            wheel_acc: 0.0,
            settings_window: SettingsWindow::default(),
            show_about: false,
            save_dialog: None,
            bulk_dialog: None,
            bulk_job: None,
            last_title: String::new(),
            plugins: Plugins::new(),
            builtin,
        };
        app.plugins.rescan(app.settings.susie_dir.as_deref());
        app.rebuild_registry();
        if !start.is_empty() {
            app.open(start, &cc.egui_ctx);
        }
        app
    }

    /// 設定（プラグインの ON/OFF・優先）を読み込み部の一覧に反映する。
    fn rebuild_registry(&mut self) {
        let registry = self.plugins.registry(&self.settings);
        self.extensions = registry.decoders().flat_map(|d| d.extensions().iter().map(|e| e.to_string())).collect();
        self.decoders = (Arc::new(registry), Arc::new(self.settings.plugin_first_formats.iter().cloned().collect()));
        self.loader.set_decoders(self.decoders.clone());
        self.thumbs.set_decoders(self.decoders.clone());
        self.files.refresh(&self.extensions, self.settings.sort);
        // 読めなかったページは、新しいプラグインで読み直してみる
        self.images.retain(|_, r| r.is_ok());
        self.request_pages();
    }

    // ---- 開く・ページを移る ----

    fn open(&mut self, paths: Vec<PathBuf>, ctx: &egui::Context) {
        let (tx, rx) = channel();
        let (exts, order, ctx) = (self.extensions.clone(), self.settings.sort, ctx.clone());
        self.opening = Some(rx);
        // フォルダは、画像が 1 枚も無くても一覧で中をたどれるようにする
        if let [dir] = &*paths {
            if dir.is_dir() {
                self.files.go(dir.clone(), &self.extensions, self.settings.sort);
            }
        }
        std::thread::spawn(move || {
            let _ = tx.send(book::open(&paths, &exts, order));
            ctx.request_repaint();
        });
    }

    fn receive(&mut self) {
        if let Some(r) = self.opening.as_ref().and_then(|rx| rx.try_recv().ok()) {
            self.opening = None;
            match r {
                Ok(b) => {
                    self.translator.cancel();
                    self.translator.forget_characters();
                    self.images.clear();
                    // 画像ファイルの訳文は、別のフォルダへ移っても残しておく。圧縮ファイルの中身は番号で覚えているので捨てる
                    self.overlays.retain(|s, _| matches!(s, PageSource::File(_)));
                    self.files.follow_book(&b, &self.extensions, self.settings.sort);
                    self.displayed = None;
                    self.book_id += 1;
                    self.current = b.start;
                    self.book = Some(b);
                    self.page_changed();
                }
                Err(e) if [book::NO_IMAGES.0, book::NO_IMAGES.1].contains(&&*e) && self.settings.show_files => {}
                Err(e) => self.notice = Some(e),
            }
        }
        while let Some(ev) = self.bulk_job.as_ref().and_then(|j| j.rx.try_recv().ok()) {
            match (ev, &mut self.bulk_job) {
                (save::Event::Progress(n), Some(j)) => j.done = n,
                (save::Event::Done(r), _) => {
                    self.bulk_job = None;
                    self.notice = Some(report(&r));
                    self.files.refresh(&self.extensions, self.settings.sort);
                }
                _ => {}
            }
        }
        while let Some(l) = self.loader.poll() {
            if l.book == self.book_id {
                let shown = l.result.map(|mut decoded| {
                    let image = Arc::new(std::mem::replace(&mut decoded.image, RgbaImage::new(0, 0)));
                    let layer = Layer::new("page".into(), image.clone());
                    Shown { decoded, image, layer }
                });
                self.images.insert(l.source, shown);
            }
        }
        while let Some(ev) = self.translator.poll() {
            if let translate::Event::Page { source, result } = ev {
                let o = match result {
                    Ok(Some(png)) => Overlay::Text { png, layer: None },
                    Ok(None) => Overlay::Empty,
                    Err(e) => Overlay::Failed(e),
                };
                self.overlays.insert(source, o);
            }
        }
    }

    fn count(&self) -> usize {
        self.book.as_ref().map_or(0, |b| b.pages.len())
    }

    /// 今のページを含む組。
    fn target(&self) -> Option<View> {
        spread::view_at(self.current, self.count(), self.settings.page_mode)
    }

    fn page(&self, i: usize) -> Option<&Page> {
        self.book.as_ref()?.pages.get(i)
    }

    /// 表示中の組の先頭のページと、その画像（保存に使う）。
    fn current_decoded(&self) -> Option<(&Page, &Shown)> {
        let page = self.page(self.displayed?.first)?;
        Some((page, self.images.get(&page.source)?.as_ref().ok()?))
    }

    fn navigate(&mut self, nav: Nav) {
        let (count, mode) = (self.count(), self.settings.page_mode);
        let Some(here) = self.target() else { return };
        let next = match nav {
            Nav::First => Some(0),
            Nav::Last => spread::view_at(count - 1, count, mode).map(|v| v.first),
            Nav::Next => spread::turn(self.current, count, mode, Turn::Next),
            Nav::Prev => spread::turn(self.current, count, mode, Turn::Prev),
        };
        if let Some(n) = next.filter(|n| *n != here.first) {
            self.current = n;
            self.page_changed();
        }
    }

    /// 表示する組が変わった。翻訳中ならすぐにやめ、オート翻訳なら移った先を翻訳する。
    fn page_changed(&mut self) {
        self.translator.cancel();
        self.show_original = false;
        self.want_translate = self.settings.auto_translate.then_some(false);
        if let Some(p) = self.page(self.current).map(|p| p.source.clone()) {
            self.files.follow_page(&p);
        }
        self.request_pages();
    }

    /// 表示する組と、その前後のページの読み込みを頼む。
    fn request_pages(&mut self) {
        let (Some(book), Some(v)) = (&self.book, self.target()) else { return };
        let count = book.pages.len();
        let mode = self.settings.page_mode;
        let last = v.second.unwrap_or(v.first);
        let mut wanted: Vec<usize> = v.pages().collect();
        for to in [Turn::Next, Turn::Prev] {
            if let Some(n) = spread::turn(self.current, count, mode, to).and_then(|p| spread::view_at(p, count, mode)) {
                wanted.extend(n.pages());
            }
        }
        // 離れたページは忘れる（表示中のものは、次がそろうまで残す）
        let near = v.first.saturating_sub(KEEP)..=last + KEEP;
        let keep: HashSet<&PageSource> = book
            .pages
            .iter()
            .enumerate()
            .filter(|(i, _)| near.contains(i) || self.displayed.is_some_and(|d| d.pages().any(|p| p == *i)))
            .map(|(_, p)| &p.source)
            .collect();
        self.images.retain(|s, _| keep.contains(s));
        for (s, o) in &mut self.overlays {
            if let Overlay::Text { layer, .. } = o {
                if !keep.contains(s) {
                    *layer = None;
                }
            }
        }
        let requests = wanted
            .into_iter()
            .map(|i| &book.pages[i])
            .filter(|p| !self.images.contains_key(&p.source))
            .map(|p| Request { book: self.book_id, container: book.container.clone(), page: p.clone() })
            .collect();
        self.loader.want(requests);
    }

    fn loaded(&self, v: View) -> bool {
        v.pages().all(|i| self.page(i).is_some_and(|p| self.images.contains_key(&p.source)))
    }

    /// 読み込みがそろったら表示を切り替える。
    fn update_displayed(&mut self) {
        let target = self.target();
        if target != self.displayed && target.is_some_and(|v| self.loaded(v)) {
            self.displayed = target;
            self.reset_scroll = true;
        }
    }

    // ---- 翻訳 ----

    /// 表示中の組のページのうち、読み込めたもの。
    fn visible(&self) -> Vec<(PageSource, &Shown)> {
        self.displayed
            .iter()
            .flat_map(|v| v.pages())
            .filter_map(|i| {
                let s = &self.page(i)?.source;
                Some((s.clone(), self.images.get(s)?.as_ref().ok()?))
            })
            .collect()
    }

    /// 表示中のページがすべて翻訳済みか。
    fn translated(&self) -> bool {
        let v = self.visible();
        !v.is_empty()
            && self.displayed == self.target()
            && v.iter().all(|(s, _)| matches!(self.overlays.get(s), Some(Overlay::Empty | Overlay::Text { .. })))
    }

    fn missing_key(&self) -> Option<&'static str> {
        if self.settings.translate_key().trim().is_empty() {
            return Some(t("翻訳の APIキーが設定されていません。「表示 → 設定」で入力してください。", "No API key is set for translation. Enter one in View > Settings."));
        }
        if self.settings.ocr_engine == OcrEngine::Vision && self.settings.vision_key.trim().is_empty() {
            return Some(t("Google Cloud Vision の APIキーが設定されていません。「表示 → 設定」で入力してください。", "No API key is set for Google Cloud Vision. Enter one in View > Settings."));
        }
        None
    }

    /// 翻訳ボタン。翻訳中なら中止、翻訳済みなら原文と訳文の切り替え。
    fn translate_button(&mut self) {
        if self.translator.is_running() || self.want_translate == Some(true) {
            self.translator.cancel();
            self.want_translate = None;
        } else if self.translated() {
            self.show_original = !self.show_original;
        } else if self.target().is_some() {
            if let Some(why) = self.missing_key() {
                self.notice = Some(why.into());
                self.settings_window.open = true;
                return;
            }
            self.show_original = false;
            self.want_translate = Some(true);
        }
    }

    /// 表示がそろっていれば、頼まれていた翻訳を始める。
    fn start_translation(&mut self, ctx: &egui::Context) {
        let Some(manual) = self.want_translate else { return };
        if self.displayed != self.target() || self.displayed.is_none() {
            return;
        }
        self.want_translate = None;
        if let Some(why) = self.missing_key() {
            // キーが無いままのオート翻訳は、同じ知らせを出し続けないよう切る
            self.settings.auto_translate = false;
            self.notice = Some(why.into());
            self.settings_window.open = true;
            return;
        }
        let inputs: Vec<Input> = self
            .visible()
            .into_iter()
            .filter(|(s, _)| match self.overlays.get(s) {
                None => true,
                // 失敗したページは、ボタンを押したときだけやり直す
                Some(Overlay::Failed(_)) => manual,
                Some(_) => false,
            })
            .map(|(source, s)| Input {
                source,
                image: s.image.clone(),
                display_width: s.layer.shown_width().unwrap_or(s.image.width()),
            })
            .collect();
        if !inputs.is_empty() {
            for i in &inputs {
                self.overlays.remove(&i.source);
            }
            self.translator.start(inputs, self.settings.clone(), ctx.clone());
        }
    }

    /// 設定の変化を保存し、要るものは反映する。
    fn apply_settings(&mut self) {
        if self.settings == self.saved {
            return;
        }
        let (old, new) = (std::mem::replace(&mut self.saved, self.settings.clone()), &self.settings);
        let retranslate = (old.translate_api, old.model(), &old.source_lang, &old.target_lang, old.ocr_engine, old.vertical_ja)
            != (new.translate_api, new.model(), &new.source_lang, &new.target_lang, new.ocr_engine, new.vertical_ja);
        let restyle = (&old.font_family, old.fill_opacity) != (&new.font_family, new.fill_opacity);
        let auto_on = new.auto_translate && !old.auto_translate;
        let language = old.ui_language != new.ui_language;
        if language {
            new.ui_language.apply();
        }
        if let Err(e) = new.save() {
            self.notice = Some(e);
        }
        if retranslate || restyle {
            self.translator.cancel();
            self.overlays.clear();
        }
        if language {
            // 作り置きしてある文を、新しい言語にする
            if let Some(b) = &mut self.book {
                for p in &mut b.pages {
                    if let PageSource::Pdf(i) = p.source {
                        p.entry.name = book::pdf_page_name(i);
                    }
                }
            }
            self.files.resort(self.book.as_ref(), self.settings.sort);
            self.plugins.rescan(self.settings.susie_dir.as_deref());
        }
        let new = &self.settings;
        if old.thumb_cache_mb != new.thumb_cache_mb {
            self.thumbs.set_limit(new.thumb_cache_mb);
        }
        if auto_on || (retranslate && self.settings.auto_translate) {
            self.want_translate = Some(auto_on);
        }
        if old.page_mode != self.settings.page_mode {
            self.page_changed();
        }
        if old.sort != self.settings.sort {
            if let Some(b) = &mut self.book {
                self.current = b.sort(self.settings.sort, self.current);
            }
            self.files.resort(self.book.as_ref(), self.settings.sort);
            if self.book.is_some() {
                // ページ番号が変わるので、表示中の組も決め直す
                self.displayed = None;
                self.page_changed();
            }
        }
        self.reset_scroll |= old.scale_mode != self.settings.scale_mode || old.binding != self.settings.binding;
    }

    fn update_title(&mut self, ctx: &egui::Context) {
        let title = match (self.page(self.current), &self.book) {
            (Some(p), Some(b)) => {
                let of = b.title.as_ref().map(|t| format!("{t} - ")).unwrap_or_default();
                format!("{of}{} ({}) - {}", p.entry.name, self.position(), APP_NAME.get())
            }
            _ => APP_NAME.get().to_string(),
        };
        if title != self.last_title {
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(title.clone()));
            self.last_title = title;
        }
    }

    /// "3-4/120" のような現在位置。
    fn position(&self) -> String {
        match self.target() {
            Some(View { first, second: Some(s) }) => format!("{}-{}/{}", first + 1, s + 1, self.count()),
            Some(v) => format!("{}/{}", v.first + 1, self.count()),
            None => String::new(),
        }
    }

    fn open_dialog(&mut self, ctx: &egui::Context, folder: bool) {
        let dlg = rfd::FileDialog::new();
        let picked = if folder {
            dlg.pick_folder().map(|p| vec![p])
        } else {
            let mut exts: Vec<&str> = self.extensions.iter().map(String::as_str).collect();
            exts.extend(ARCHIVE_EXTS);
            exts.push("pdf");
            exts.sort_unstable();
            dlg.add_filter(t("画像・圧縮ファイル・PDF", "Images, archives and PDFs"), &exts).add_filter(t("すべてのファイル", "All files"), &["*"]).pick_files()
        };
        if let Some(paths) = picked {
            self.open(paths, ctx);
        }
    }

    fn start_save(&mut self) {
        if let Some((_, img)) = self.current_decoded() {
            let stats = ImageStats::of(&img.image);
            // PNG はどんな画像でも保存できる
            self.save_dialog = Some(SaveDialog { stats, format: SaveFormat::Png });
        }
    }

    fn do_save(&mut self, format: SaveFormat) {
        let Some((page, img)) = self.current_decoded() else { return };
        let (stem, _) = save::split_name(page, self.book.as_ref().and_then(|b| b.title.as_deref()));
        let mut dlg = rfd::FileDialog::new()
            .set_file_name(format!("{stem}.{}", format.extension()))
            .add_filter(format.name(), &[format.extension()]);
        if let PageSource::File(p) = &page.source {
            if let Some(dir) = p.parent() {
                dlg = dlg.set_directory(dir);
            }
        }
        let Some(path) = dlg.save_file() else { return };
        let result = std::fs::File::create(&path)
            .map_err(|e| e.to_string())
            .and_then(|mut f| rgv_formats::save::save(&img.image, format, &mut f));
        self.notice = Some(match result {
            Ok(()) => tf!("{} に保存しました。", "Saved to {}.", path.display()),
            Err(e) => tf!("保存できませんでした: {e}", "Could not save: {e}"),
        });
    }

    // ---- 翻訳済画像の保存 ----

    /// 表示中のページのうち、訳文のあるもの。
    fn translated_pages(&self) -> Vec<usize> {
        let has = |i: &usize| self.page(*i).is_some_and(|p| matches!(self.overlays.get(&p.source), Some(Overlay::Text { .. })));
        self.displayed.iter().flat_map(|v| v.pages()).filter(has).collect()
    }

    /// 表示中の翻訳済みのページを、名前を付けて保存する。2 ページとも翻訳済みなら 1 枚ずつ尋ねる。
    fn save_translated(&mut self) {
        let mut messages = Vec::new();
        for i in self.translated_pages() {
            let Some(page) = self.page(i) else { continue };
            let (Some(Ok(shown)), Some(Overlay::Text { png, .. })) = (self.images.get(&page.source), self.overlays.get(&page.source)) else { continue };
            let (stem, ext) = save::split_name(page, self.book.as_ref().and_then(|b| b.title.as_deref()));
            let ext = save::format_of(&ext).map_or("png".to_string(), |_| ext.to_lowercase());
            let mut kinds = vec![("PNG", "png"), ("JPEG", "jpg"), (t("WebP（可逆）", "WebP (lossless)"), "webp"), ("BMP", "bmp"), ("TIFF", "tif")];
            // 元と同じ形式を先頭に置く（初めに選ばれる）
            kinds.sort_by_key(|(_, e)| save::format_of(e) != save::format_of(&ext));
            let mut dlg = rfd::FileDialog::new().set_file_name(format!("{stem}{}.{ext}", self.settings.save_suffix));
            for (name, e) in kinds {
                dlg = dlg.add_filter(name, &[e]);
            }
            if let Some(dir) = self.home_dir(page) {
                dlg = dlg.set_directory(dir);
            }
            let Some(mut path) = dlg.save_file() else { continue };
            // 上書きの確認は保存の画面が済ませている。拡張子をこちらで足したときだけは、確認していない名前になる
            let mut confirmed = true;
            let format = path.extension().and_then(|e| save::format_of(&e.to_string_lossy())).unwrap_or_else(|| {
                path.as_mut_os_string().push(".png");
                confirmed = false;
                SaveFormat::Png
            });
            let result = translate::decode_overlay(png)
                .and_then(|o| save::compose(&shown.image, &o))
                .ok_or_else(|| t("訳文を重ねられません", "Could not overlay the translation").to_string())
                .and_then(|img| save::write(&img, format, &path, confirmed));
            messages.push(match result {
                Ok(()) => tf!("{} に保存しました。", "Saved to {}.", path.display()),
                Err(e) => tf!("保存できませんでした: {e}", "Could not save: {e}"),
            });
        }
        if !messages.is_empty() {
            self.notice = Some(messages.join("\n"));
            self.files.refresh(&self.extensions, self.settings.sort);
        }
    }

    /// そのページの画像、または入っている圧縮ファイル・PDF のあるフォルダ。
    fn home_dir(&self, page: &Page) -> Option<PathBuf> {
        let file = match (&page.source, self.book.as_ref().map(|b| &b.place)) {
            (PageSource::File(p), _) | (_, Some(Place::Archive(p))) => p,
            _ => return None,
        };
        file.parent().map(Path::to_path_buf)
    }

    /// ファイル一覧で選ばれている画像のうち、翻訳済みのものを保存する準備をする。
    fn start_bulk_save(&mut self) {
        let (pages, container, place) = self.files.selected_images();
        // 今の本と違う圧縮ファイルの一覧が残っていることはないが、番号の取り違えは防いでおく
        let same_book = self.book.as_ref().is_some_and(|b| Some(&b.place) == place);
        let archive = match place {
            Some(Place::Archive(p)) => Some(p.clone()),
            _ => None,
        };
        let container = container.unwrap_or_else(|| Arc::new(Container::Files));
        let total = pages.len();
        let items: Vec<save::Item> = pages
            .into_iter()
            .filter_map(|page| {
                let Some(Overlay::Text { png, .. }) = self.overlays.get(&page.source) else { return None };
                let file = match &page.source {
                    PageSource::File(p) => p,
                    _ if same_book => archive.as_ref()?,
                    _ => return None,
                };
                let dir = file.parent()?.to_path_buf();
                let book = archive.as_deref().map(book::file_name);
                Some(save::Item { overlay: png.clone(), dir, book, container: container.clone(), page })
            })
            .collect();
        if items.is_empty() {
            self.settings.show_files = true;
            self.notice = Some(
                t(
                    "左のファイル一覧で、翻訳済みの画像（「訳」の印が付いたもの）を選んでください。\n\
                     Ctrl を押しながらのクリックで 1 枚ずつ、Shift で範囲、一覧の上で Ctrl+A を押すとすべて選べます。",
                    "Select translated images (marked with \"T\") in the file list on the left.\n\
                     Ctrl+click adds one image, Shift selects a range, and Ctrl+A over the list selects them all.",
                )
                .into(),
            );
            return;
        }
        self.bulk_dialog = Some(BulkDialog { untranslated: total - items.len(), items, dir: None, overwrite: false });
    }

    fn bulk_window(&mut self, ctx: &egui::Context) {
        let Some(dlg) = &mut self.bulk_dialog else { return };
        let s = &mut self.settings;
        let (mut open, mut go) = (true, false);
        let window = egui::Window::new(t("翻訳済画像を一括保存", "Save translated images")).id(egui::Id::unique("bulk save")).open(&mut open).collapsible(false).resizable(false);
        window.pivot(egui::Align2::CENTER_CENTER).default_pos(ctx.content_rect().center()).show(ctx, |ui| {
            ui.set_width(440.0);
            ui.label(tf!("{} 枚を保存します。", "Images to save: {}", dlg.items.len()));
            if dlg.untranslated > 0 {
                ui.weak(tf!("選んだうち {} 枚は、翻訳していないか文字が無いため除きます。", "Selected images left out because they are not translated or have no text: {}", dlg.untranslated));
            }
            ui.add_space(6.0);
            egui::Grid::new("bulk").num_columns(2).spacing([12.0, 8.0]).show(ui, |ui| {
                ui.label(t("名前の後ろに付ける文字", "Text added to the name"));
                ui.add(egui::TextEdit::singleline(&mut s.save_suffix).desired_width(200.0));
                ui.end_row();
                ui.label(t("形式", "Format"));
                ui.horizontal(|ui| {
                    for f in BulkFormat::ALL {
                        ui.radio_value(&mut s.bulk_format, f, f.label());
                    }
                });
                ui.end_row();
                ui.label(t("保存先", "Save in"));
                ui.horizontal(|ui| {
                    let text = match &dlg.dir {
                        Some(d) => d.display().to_string(),
                        None if dlg.items[0].book.is_some() => dlg.items[0].dir.display().to_string(),
                        None => t("元の画像と同じ場所", "Same folder as the originals").into(),
                    };
                    if ui.button(t("変更…", "Change...")).clicked() {
                        if let Some(d) = rfd::FileDialog::new().set_directory(&dlg.items[0].dir).pick_folder() {
                            dlg.dir = Some(d);
                        }
                    }
                    ui.add(egui::Label::new(&text).truncate()).on_hover_text(&text);
                });
                ui.end_row();
            });
            ui.checkbox(&mut dlg.overwrite, t("同じ名前のファイルがあれば上書きする", "Overwrite files with the same name"));
            let (stem, ext) = save::split_name(&dlg.items[0].page, dlg.items[0].book.as_deref());
            let ext = match s.bulk_format {
                BulkFormat::Same if save::format_of(&ext).is_some() => ext,
                BulkFormat::Jpeg => "jpg".into(),
                _ => "png".into(),
            };
            ui.add(egui::Label::new(egui::RichText::new(tf!("例: {stem}{}.{ext}", "Example: {stem}{}.{ext}", s.save_suffix)).weak()).truncate());
            let bad = save::bad_char(&s.save_suffix);
            if let Some(c) = bad {
                ui.colored_label(Color32::from_rgb(230, 90, 90), tf!("「{c}」はファイル名に使えません。", "\"{c}\" cannot be used in a file name."));
            }
            ui.add_space(6.0);
            go = ui.add_enabled(bad.is_none(), egui::Button::new(t("保存", "Save"))).clicked();
        });
        if go {
            let Some(dlg) = self.bulk_dialog.take() else { return };
            let mut items = dlg.items;
            if let Some(d) = &dlg.dir {
                items.iter_mut().for_each(|i| i.dir = d.clone());
            }
            let s = &self.settings;
            let o = save::Options { suffix: s.save_suffix.clone(), format: s.bulk_format, overwrite: dlg.overwrite };
            let total = items.len();
            let rx = save::start(items, o, self.decoders.clone(), ctx.clone());
            self.bulk_job = Some(BulkJob { rx, done: 0, total });
        } else if !open {
            self.bulk_dialog = None;
        }
    }

    // ---- ファイル一覧 ----

    fn file_panel(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let shown: Vec<PageSource> = self.target().iter().flat_map(|v| v.pages()).filter_map(|i| Some(self.page(i)?.source.clone())).collect();
        let mut view = self.settings.file_view;
        let overlays = &self.overlays;
        let mut cx = files::Context {
            view: &mut view,
            thumbs: &mut self.thumbs,
            extensions: &self.extensions,
            sort: self.settings.sort,
            current: &|s| shown.contains(s),
            translated: &|s| matches!(overlays.get(s), Some(Overlay::Text { .. })),
        };
        let list = &mut self.files;
        let r = egui::Panel::left("files")
            .resizable(true)
            .default_size(self.settings.files_width)
            .size_range(160.0..=700.0)
            .show(ui, |ui| list.show(ui, &mut cx));
        self.settings.file_view = view;
        self.files_rect = Some(r.response.rect);
        let width = r.response.rect.width();
        // 幅を変えている最中は、設定を書き込まない
        if (width - self.settings.files_width).abs() > 1.0 && !ctx.input(|i| i.pointer.any_down()) {
            self.settings.files_width = width.round();
        }
        match r.inner {
            Some(files::Action::Show(source)) => {
                let at = self.book.as_ref().and_then(|b| b.pages.iter().position(|p| p.source == source));
                match (at, source) {
                    (Some(i), _) if i != self.current => {
                        self.current = i;
                        self.page_changed();
                    }
                    (None, PageSource::File(p)) => self.open(vec![p], ctx),
                    _ => {}
                }
            }
            Some(files::Action::Open(p)) => self.open(vec![p], ctx),
            None => {}
        }
    }

    /// ファイル一覧の上に落とされたか。
    fn dropped_on_files(&self, ctx: &egui::Context) -> bool {
        self.files_rect.is_some_and(|r| cursor(ctx).is_some_and(|p| r.contains(p)))
    }

    fn toggle_fullscreen(&self, ctx: &egui::Context) {
        let fs = ctx.input(|i| i.viewport().fullscreen.unwrap_or(false));
        ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(!fs));
    }

    // ---- 画面の各部 ----

    fn menu_bar(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        egui::MenuBar::new().ui(ui, |ui| {
            ui.menu_button(t("ファイル", "File"), |ui| {
                if ui.button(t("開く…", "Open...")).clicked() {
                    ui.close();
                    self.open_dialog(ctx, false);
                }
                if ui.button(t("フォルダを開く…", "Open folder...")).clicked() {
                    ui.close();
                    self.open_dialog(ctx, true);
                }
                if ui.add_enabled(self.current_decoded().is_some(), egui::Button::new(t("名前を付けて保存…", "Save as..."))).clicked() {
                    ui.close();
                    self.start_save();
                }
                ui.separator();
                if ui.add_enabled(!self.translated_pages().is_empty(), egui::Button::new(t("翻訳済画像を保存…", "Save translated image..."))).clicked() {
                    ui.close();
                    self.save_translated();
                }
                let any = self.bulk_job.is_none() && self.overlays.values().any(|o| matches!(o, Overlay::Text { .. }));
                if ui.add_enabled(any, egui::Button::new(t("翻訳済画像を一括保存…", "Save translated images in bulk..."))).clicked() {
                    ui.close();
                    self.start_bulk_save();
                }
                ui.separator();
                if ui.button(t("終了", "Exit")).clicked() {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
            });
            ui.menu_button(t("表示", "View"), |ui| {
                if ui.button(t("全画面", "Full screen")).clicked() {
                    ui.close();
                    self.toggle_fullscreen(ctx);
                }
                if ui.button(t("設定…", "Settings...")).clicked() {
                    ui.close();
                    self.settings_window.open = true;
                }
            });
            ui.menu_button(t("ヘルプ", "Help"), |ui| {
                if ui.button(t("このソフトについて", "About")).clicked() {
                    ui.close();
                    self.show_about = true;
                }
            });
        });
    }

    fn toolbar(&mut self, ui: &mut egui::Ui) {
        ui.horizontal_wrapped(|ui| {
            let tip = if self.settings.show_files { t("ファイル一覧をしまう", "Hide the file list") } else { t("ファイル一覧を出す", "Show the file list") };
            files::toggle_button(ui, &mut self.settings.show_files).on_hover_text(tip);
            ui.separator();
            let has = self.count() > 0;
            let buttons = [
                ("◀◀", t("先頭のページへ", "First page"), Nav::First),
                ("◀", t("前のページへ", "Previous page"), Nav::Prev),
                ("▶", t("次のページへ", "Next page"), Nav::Next),
                ("▶▶", t("末尾のページへ", "Last page"), Nav::Last),
            ];
            for (icon, tip, nav) in buttons {
                if ui.add_enabled(has, egui::Button::new(icon)).on_hover_text(tip).clicked() {
                    self.navigate(nav);
                }
            }
            ui.separator();
            let s = &mut self.settings;
            select(ui, "sort", t("並び順", "Sort order"), &mut s.sort, SortOrder::ALL.map(|(o, _)| o), SortOrder::label);
            select(ui, "scale", t("表示サイズ", "Display size"), &mut s.scale_mode, ScaleMode::ALL, ScaleMode::label);
            ui.checkbox(&mut s.aspect_correction, t("縦横比補正", "Aspect correction"));
            select(ui, "binding", t("開き方向", "Reading direction"), &mut s.binding, Binding::ALL, Binding::label);
            select(ui, "pages", t("2ページ表示", "Two-page view"), &mut s.page_mode, PageMode::ALL, PageMode::label);
            ui.separator();

            let (label, tip) = if self.translator.is_running() {
                (t("中止", "Stop"), t("翻訳をやめる（T）", "Stop translating (T)"))
            } else if self.translated() && !self.show_original {
                (t("原文", "Original"), t("原文を表示する（T）", "Show the original (T)"))
            } else {
                (t("翻訳", "Translate"), t("表示中のページを翻訳する（T）", "Translate the pages on screen (T)"))
            };
            // 文字が変わっても、ボタンの幅は変えない
            let button = egui::Button::new(label).min_size(Vec2::new(44.0, 0.0));
            if ui.add_enabled(has, button).on_hover_text(tip).clicked() {
                self.translate_button();
            }
            ui.checkbox(&mut self.settings.auto_translate, t("オート翻訳", "Auto-translate"));
        });
    }

    fn status_bar(&self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            if self.count() > 0 {
                ui.label(self.position());
                ui.separator();
            }
            if self.opening.is_some() || self.displayed != self.target() {
                ui.spinner();
                ui.label(t("読み込み中…", "Loading..."));
            }
            if let Some(j) = &self.bulk_job {
                ui.spinner();
                ui.label(tf!("保存中… {}/{}", "Saving... {}/{}", j.done, j.total));
                ui.separator();
            }
            if let Some(note) = self.translator.note(&self.settings) {
                ui.colored_label(Color32::from_rgb(230, 160, 60), note);
                ui.separator();
            }
            for i in self.displayed.iter().flat_map(|v| v.pages()) {
                let Some(p) = self.page(i) else { continue };
                if let Some(Ok(s)) = self.images.get(&p.source) {
                    ui.label(self.describe(p, s));
                    for w in &s.decoded.warnings {
                        ui.colored_label(Color32::YELLOW, w);
                    }
                }
                match self.overlays.get(&p.source) {
                    Some(Overlay::Empty) => _ = ui.weak(t("（文字が見つかりませんでした）", "(no text found)")),
                    Some(Overlay::Failed(e)) => {
                        let short: String = e.chars().take(60).collect();
                        ui.colored_label(Color32::from_rgb(230, 90, 90), tf!("翻訳に失敗: {short}", "Translation failed: {short}")).on_hover_text(e);
                    }
                    _ => {}
                }
            }
        });
    }

    fn describe(&self, page: &Page, s: &Shown) -> String {
        let d = &s.decoded;
        let mut text = format!("{}  {}x{}", page.entry.name, s.image.width(), s.image.height());
        if !d.aspect.is_square() {
            text += &tf!("  ドット比 {}:{}", "  pixel ratio {}:{}", d.aspect.x, d.aspect.y);
            if !self.settings.aspect_correction {
                text += t("（補正なし）", " (not corrected)");
            }
        }
        if let Some(c) = &d.comment {
            let c = encoding_rs::SHIFT_JIS.decode(c).0;
            let c = c.trim();
            if !c.is_empty() {
                text += &tf!("  「{c}」", "  \"{c}\"");
            }
        }
        text
    }

    /// 表示する各ページの位置（全体の左上が原点、物理ピクセルでの等倍）と、全体の大きさ。
    fn layout(&self, v: View) -> (Vec<(usize, Rect)>, Vec2) {
        let pages = spread::left_to_right(v, self.settings.binding);
        let natural = |i: usize| -> Option<Vec2> {
            let s = self.images.get(&self.page(i)?.source)?.as_ref().ok()?;
            let (w, h) = (s.image.width(), s.image.height());
            let (w, h) = if self.settings.aspect_correction { s.decoded.aspect.corrected_size(w, h) } else { (w, h) };
            Some(Vec2::new(w as f32, h as f32))
        };
        let mut sizes: Vec<Option<Vec2>> = pages.iter().map(|&i| natural(i)).collect();
        // 読めなかったページは、隣と同じ大きさの枠にする
        let stand_in = sizes.iter().flatten().next().copied().unwrap_or(Vec2::new(850.0, 1200.0));
        let tall = sizes.iter().flatten().map(|s| s.y).fold(0.0, f32::max).max(1.0);
        for s in &mut sizes {
            let v = s.unwrap_or(stand_in);
            // 見開きは高さをそろえる（元のサイズのときはそのまま）
            *s = Some(if self.settings.scale_mode == ScaleMode::Original { v } else { v * (tall / v.y) });
        }
        let sizes: Vec<Vec2> = sizes.into_iter().flatten().collect();
        let total = Vec2::new(sizes.iter().map(|s| s.x).sum(), sizes.iter().map(|s| s.y).fold(0.0, f32::max));
        let mut x = 0.0;
        let rects = pages
            .into_iter()
            .zip(sizes)
            .map(|(i, s)| {
                let r = Rect::from_min_size(egui::pos2(x, (total.y - s.y) / 2.0), s);
                x += s.x;
                (i, r)
            })
            .collect();
        (rects, total)
    }

    fn draw_page(&mut self, ui: &egui::Ui, index: usize, rect: Rect) {
        let ctx = ui.ctx().clone();
        let ppp = ctx.pixels_per_point();
        // 画素の境目に合わせる（ぼやけを防ぎ、見開きの間に隙間を作らない）
        let snap = |p: egui::Pos2| egui::pos2((p.x * ppp).round() / ppp, (p.y * ppp).round() / ppp);
        let rect = Rect::from_min_max(snap(rect.min), snap(rect.max));
        let size = [(rect.width() * ppp).round() as u32, (rect.height() * ppp).round() as u32];
        let uv = Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
        let Some(source) = self.page(index).map(|p| p.source.clone()) else { return };
        match self.images.get_mut(&source) {
            Some(Ok(s)) => {
                ui.painter().image(s.layer.texture(&ctx, size), rect, uv, Color32::WHITE);
            }
            Some(Err(e)) => {
                ui.painter().rect_stroke(rect.shrink(1.0), 0.0, (1.0, Color32::DARK_GRAY), egui::StrokeKind::Inside);
                let font = egui::FontId::proportional(15.0);
                let name = self.book.as_ref().and_then(|b| b.pages.get(index)).map_or("", |p| p.entry.name.as_str());
                let g = ui.painter().layout(format!("{name}\n{e}"), font, Color32::GRAY, (rect.width() - 16.0).max(50.0));
                ui.painter().galley(rect.center() - g.size() / 2.0, g, Color32::GRAY);
                return;
            }
            None => return,
        }
        if self.show_original {
            return;
        }
        if let Some(Overlay::Text { png, layer }) = self.overlays.get_mut(&source) {
            if layer.is_none() {
                *layer = translate::decode_overlay(png).map(|i| Layer::new("overlay".into(), Arc::new(i)).smooth());
            }
            if let Some(l) = layer {
                ui.painter().image(l.texture(&ctx, size), rect, uv, Color32::WHITE);
            }
        }
    }

    fn view(&mut self, ui: &mut egui::Ui, ctx: &egui::Context, fullscreen: bool) {
        let area = ui.max_rect();
        // 画像表示部分全体でクリックを受ける
        let bg = ui.interact(area, ui.scope_id().with("view"), Sense::click());
        let mut responses = vec![bg];

        if let Some(v) = self.displayed {
            let (rects, total) = self.layout(v);
            let natural = total / ctx.pixels_per_point();
            let avail = area.size();
            let scale = self.settings.scale_mode.scale(natural.into(), avail.into());
            let size = natural * scale;
            let k = size.x / total.x;
            let place = |origin: egui::Pos2, r: Rect| Rect::from_min_size(origin + r.min.to_vec2() * k, r.size() * k);

            if size.x > avail.x + 0.5 || size.y > avail.y + 0.5 {
                // 入りきらない時はスクロールバーとドラッグで動かす。全画面ではバーを出さない
                use egui::scroll_area::{DragScroll, ScrollArea, ScrollBarVisibility, ScrollSource};
                // 端のぼかしは絵を汚すので切る
                ui.spacing_mut().scroll.fade.strength = 0.0;
                let mut sa = ScrollArea::both()
                    .id_salt("page")
                    .auto_shrink(false)
                    .scroll_bar_visibility(if fullscreen {
                        ScrollBarVisibility::AlwaysHidden
                    } else {
                        ScrollBarVisibility::VisibleWhenNeeded
                    })
                    .scroll_source(ScrollSource {
                        scroll_bar: true,
                        drag: DragScroll::Always,
                        mouse_wheel: !self.settings.wheel_nav,
                    });
                if std::mem::take(&mut self.reset_scroll) {
                    // 読み始めの角から見せる
                    let x = if self.settings.binding == Binding::Right { (size.x - avail.x).max(0.0) } else { 0.0 };
                    sa = sa.scroll_offset(Vec2::new(x, 0.0));
                }
                let r = sa.show(ui, |ui| {
                    // 片方の向きだけはみ出す時は、もう片方を中央に
                    let (rect, resp) = ui.allocate_exact_size(size.max(ui.available_size()), Sense::click());
                    let origin = rect.min + ((rect.size() - size) / 2.0).max(Vec2::ZERO);
                    for (i, r) in rects {
                        self.draw_page(ui, i, place(origin, r));
                    }
                    resp
                });
                responses.push(r.inner);
            } else {
                let origin = area.center() - size / 2.0;
                for (i, r) in rects {
                    self.draw_page(ui, i, place(origin, r));
                }
            }
        } else if self.count() == 0 && self.opening.is_none() {
            ui.painter().text(
                area.center(),
                egui::Align2::CENTER_CENTER,
                t("画像・フォルダ・圧縮ファイル・PDF をここへドラッグ＆ドロップしてください", "Drag and drop images, a folder, an archive or a PDF here"),
                egui::FontId::proportional(16.0),
                Color32::GRAY,
            );
        }

        if self.translator.is_running() {
            banner(ui, area, t("翻訳中……", "Translating..."));
        }

        // クリック（開き方向で向きが変わる。設定で反転・無効）
        let nav = |b: MouseButton| {
            let next = (spread::click(b, self.settings.binding) == Turn::Next) != self.settings.click_reverse;
            if next { Nav::Next } else { Nav::Prev }
        };
        let (left, right) = (nav(MouseButton::Left), nav(MouseButton::Right));
        for r in &responses {
            if r.double_clicked() {
                self.pending_click = None;
                self.toggle_fullscreen(ctx);
            } else if r.clicked() && self.settings.click_nav {
                self.pending_click = Some((left, Instant::now()));
            }
            if r.secondary_clicked() && self.settings.click_nav {
                self.navigate(right);
            }
        }

        // ホイール（上で次、下で前。設定で反転・無効）
        let on_view = ctx.pointer_hover_pos().is_some_and(|p| {
            area.contains(p) && ctx.layer_id_at(p).is_none_or(|l| l.order == egui::Order::Background)
        });
        if self.settings.wheel_nav && on_view {
            self.wheel_acc += wheel_delta(ctx);
            if self.wheel_acc.abs() >= WHEEL_STEP {
                let up = self.wheel_acc > 0.0;
                self.wheel_acc = 0.0;
                self.navigate(if up != self.settings.wheel_reverse { Nav::Next } else { Nav::Prev });
            }
        } else {
            self.wheel_acc = 0.0;
        }
    }

    fn windows(&mut self, ctx: &egui::Context) {
        if self.settings_window.show(ctx, &mut self.settings, &mut self.plugins, &self.builtin, &self.thumbs) {
            self.rebuild_registry();
        }

        self.bulk_window(ctx);

        if let Some(n) = self.notice.clone() {
            egui::Window::new(t("お知らせ", "Notice"))
                .id(egui::Id::unique("notice"))
                .collapsible(false)
                .resizable(false)
                .order(egui::Order::Foreground)
                .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
                .show(ctx, |ui| {
                    ui.label(n);
                    if ui.button("OK").clicked() {
                        self.notice = None;
                    }
                });
        }

        if self.show_about {
            let mut open = true;
            egui::Window::new(t("このソフトについて", "About")).id(egui::Id::unique("about")).open(&mut open).resizable(false).show(ctx, |ui| {
                ui.heading(format!("{} {}", APP_NAME.get(), env!("CARGO_PKG_VERSION")));
                ui.label(t("画像・圧縮ファイル・PDF を表示し、訳文を重ねるビューア", "A viewer for images, archives and PDFs that overlays translations"));
                ui.separator();
                ui.label(t("国産画像形式の原作者の皆様に感謝いたします。", "With thanks to the authors of these Japanese image formats:"));
                ui.label(t("・Pi / PIC: やなぎさわ 氏", "- Pi / PIC: Yanagisawa"));
                ui.label(t("・MAG (MAKI02): まきちゃんNET（Woody RINN 氏ほか）", "- MAG (MAKI02): Maki-chan NET (Woody RINN and others)"));
                ui.separator();
                ui.label(t("文字認識: Tesseract.js ／ PDF: PDFium ／ RAR: UnRAR", "Text recognition: Tesseract.js / PDF: PDFium / RAR: UnRAR"));
                ui.label(t("各ライセンスは licenses フォルダにあります。", "The licenses are in the licenses folder."));
            });
            self.show_about = open;
        }

        if let Some(dlg) = &mut self.save_dialog {
            let mut open = true;
            let mut chosen = None;
            egui::Window::new(t("保存する形式", "Save format"))
                .id(egui::Id::unique("save format"))
                .open(&mut open)
                .collapsible(false)
                .resizable(false)
                .show(ctx, |ui| {
                    for f in SaveFormat::ALL {
                        match f.check(&dlg.stats) {
                            Ok(()) => {
                                ui.radio_value(&mut dlg.format, f, f.name());
                            }
                            Err(why) => {
                                ui.add_enabled(false, egui::RadioButton::new(false, f.name()))
                                    .on_disabled_hover_text(why);
                            }
                        }
                    }
                    ui.separator();
                    ui.label(t("縦横比補正は保存には反映されません（元のドットのまま保存します）。", "Aspect ratio correction is not applied to the saved file (the original pixels are kept)."));
                    if ui.button(t("保存先を選ぶ…", "Choose where to save...")).clicked() {
                        chosen = Some(dlg.format);
                    }
                });
            if let Some(f) = chosen {
                self.save_dialog = None;
                self.do_save(f);
            } else if !open {
                self.save_dialog = None;
            }
        }
    }

    fn keyboard(&mut self, ctx: &egui::Context) {
        if ctx.egui_wants_keyboard_input() {
            return;
        }
        let pressed = |k: Key| ctx.input(|i| i.key_pressed(k));
        if pressed(Key::ArrowRight) || pressed(Key::PageDown) || pressed(Key::Space) {
            self.navigate(Nav::Next);
        }
        if pressed(Key::ArrowLeft) || pressed(Key::PageUp) || pressed(Key::Backspace) {
            self.navigate(Nav::Prev);
        }
        if pressed(Key::Home) {
            self.navigate(Nav::First);
        }
        if pressed(Key::End) {
            self.navigate(Nav::Last);
        }
        if pressed(Key::F11) || pressed(Key::Enter) {
            self.toggle_fullscreen(ctx);
        }
        if pressed(Key::Escape) && ctx.input(|i| i.viewport().fullscreen.unwrap_or(false)) {
            ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(false));
        }
        let plain = ctx.input(|i| i.modifiers.is_none());
        if plain && pressed(Key::T) {
            self.translate_button();
        }
        let (ctrl_o, ctrl_s) = ctx.input(|i| {
            (i.modifiers.command && i.key_pressed(Key::O), i.modifiers.command && i.key_pressed(Key::S))
        });
        if ctrl_o {
            self.open_dialog(ctx, false);
        }
        if ctrl_s {
            self.start_save();
        }
    }
}

impl eframe::App for ViewerApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        let ctx = &ctx;
        // ドラッグ＆ドロップ
        let dropped: Vec<PathBuf> = ctx.input(|i| i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).collect());
        if !dropped.is_empty() && !self.dropped_on_files(ctx) {
            self.open(dropped, ctx);
        }
        // ほかのソフトから戻ったら、ファイルが増減しているかもしれないので読み直す
        let focused = ctx.input(|i| i.focused);
        if focused && !self.focused && self.settings.show_files {
            self.files.refresh(&self.extensions, self.settings.sort);
        }
        self.focused = focused;

        self.receive();
        self.thumbs.receive(ctx);
        self.keyboard(ctx);

        // ダブルクリックでなかったと判った 1 回のクリック
        if let Some((nav, t)) = self.pending_click {
            let waited = t.elapsed();
            if waited >= DOUBLE_CLICK_WAIT {
                self.pending_click = None;
                self.navigate(nav);
            } else {
                ctx.request_repaint_after(DOUBLE_CLICK_WAIT - waited);
            }
        }
        self.update_displayed();
        self.start_translation(ctx);
        self.update_title(ctx);

        let fullscreen = ctx.input(|i| i.viewport().fullscreen.unwrap_or(false));
        if !fullscreen {
            egui::Panel::top("top").show(ui, |ui| {
                self.menu_bar(ui, ctx);
                self.toolbar(ui);
            });
            egui::Panel::bottom("status").show(ui, |ui| self.status_bar(ui));
        }
        self.files_rect = None;
        if !fullscreen && self.settings.show_files {
            self.file_panel(ui, ctx);
        }
        egui::CentralPanel::default()
            .frame(egui::Frame::NONE.fill(Color32::BLACK))
            .show(ui, |ui| self.view(ui, ctx, fullscreen));

        self.windows(ctx);
        let before = (self.current, self.want_translate);
        self.apply_settings();
        if before != (self.current, self.want_translate) || self.displayed != self.target() {
            ctx.request_repaint();
        }
    }
}

/// 一括保存の結果。
fn report(r: &save::Report) -> String {
    let mut lines = vec![tf!("{} 枚を保存しました。", "Images saved: {}", r.saved)];
    if r.existing > 0 {
        lines.push(tf!("同じ名前のファイルがあったため、{} 枚は保存しませんでした。", "Not saved because a file with the same name exists: {}", r.existing));
    }
    if !r.failed.is_empty() {
        lines.push(tf!("{} 枚は保存できませんでした。", "Could not be saved: {}", r.failed.len()));
        lines.extend(r.failed.iter().take(5).map(|f| tf!("・{f}", "- {f}")));
    }
    lines.join("\n")
}

/// マウスの位置。外からドラッグしている間は画面に位置が伝わらないので、Windows に直接尋ねる。
#[cfg(windows)]
fn cursor(ctx: &egui::Context) -> Option<egui::Pos2> {
    let mut p = windows::Win32::Foundation::POINT::default();
    // SAFETY: 書き込み先は有効な POINT
    unsafe { windows::Win32::UI::WindowsAndMessaging::GetCursorPos(&mut p) }.ok()?;
    let window = ctx.input(|i| i.viewport().inner_rect)?;
    Some((egui::vec2(p.x as f32, p.y as f32) / ctx.pixels_per_point() - window.min.to_vec2()).to_pos2())
}
#[cfg(not(windows))]
fn cursor(ctx: &egui::Context) -> Option<egui::Pos2> {
    ctx.input(|i| i.pointer.latest_pos())
}

/// プルダウン。
fn select<T: Copy + PartialEq>(
    ui: &mut egui::Ui,
    id: &str,
    tip: &str,
    value: &mut T,
    all: impl IntoIterator<Item = T>,
    label: impl Fn(T) -> &'static str,
) {
    egui::ComboBox::from_id_salt(id)
        .width(0.0)
        .selected_text(label(*value))
        .show_ui(ui, |ui| {
            for v in all {
                ui.selectable_value(value, v, label(v));
            }
        })
        .response
        .on_hover_text(tip);
}

/// 画面の中央に出す知らせ。
fn banner(ui: &egui::Ui, area: Rect, text: &str) {
    let g = ui.painter().layout_no_wrap(text.into(), egui::FontId::proportional(26.0), Color32::WHITE);
    let rect = Rect::from_center_size(area.center(), g.size() + Vec2::new(48.0, 28.0));
    ui.painter().rect_filled(rect, 10.0, Color32::from_black_alpha(200));
    ui.painter().galley(rect.center() - g.size() / 2.0, g, Color32::WHITE);
}

/// このフレームのホイール量（ポイント換算。上が正）。
fn wheel_delta(ctx: &egui::Context) -> f32 {
    ctx.input(|i| {
        i.events
            .iter()
            .filter_map(|e| match e {
                egui::Event::MouseWheel { unit, delta, .. } => Some(match unit {
                    egui::MouseWheelUnit::Point => delta.y,
                    egui::MouseWheelUnit::Line => delta.y * WHEEL_STEP,
                    egui::MouseWheelUnit::Page => delta.y * WHEEL_STEP * 10.0,
                }),
                _ => None,
            })
            .sum()
    })
}
