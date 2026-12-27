//! 左側のファイル一覧。見るためだけのもので、ファイルの移動・削除・ドラッグ＆ドロップはできない。

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver};
use std::sync::Arc;

use eframe::egui::{self, pos2, vec2, Align2, Color32, FontId, Pos2, Rect, Sense, Stroke, StrokeKind, Vec2};
use mtl_core::order::{compare, Entry, SortOrder};

use crate::book::{ext_of, file_name, Book, Container, Page, PageSource, Place, ARCHIVE_EXTS};
use crate::settings::FileView;
use crate::thumbs::{Key, Request, Thumb, Thumbs};
use ui_text::{t, tf};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Kind {
    Folder,
    /// 圧縮ファイル・PDF
    Archive,
    Image,
}

#[derive(Clone, Debug)]
pub struct Item {
    pub kind: Kind,
    /// フォルダと圧縮ファイルは `PageSource::File` に場所を入れておく
    pub page: Page,
}

/// 一覧で行われた操作。
pub enum Action {
    /// 画像を表示する
    Show(PageSource),
    /// 圧縮ファイル・PDF を開く
    Open(PathBuf),
}

type Listing = Result<Vec<Item>, String>;

#[derive(Default)]
pub struct FileList {
    place: Option<Place>,
    items: Vec<Item>,
    /// 開いた圧縮ファイルなど、画像の置き場所
    container: Option<Arc<Container>>,
    index: HashMap<PageSource, usize>,
    loading: Option<Receiver<Listing>>,
    error: Option<String>,
    selected: HashSet<PageSource>,
    /// Shift で範囲を選ぶときの起点
    anchor: Option<PageSource>,
    /// 次に表示するとき、見える所まで動かす項目
    reveal: Option<PageSource>,
    offset: f32,
    height: f32,
}

/// 一覧を描くのに要るもの。
pub struct Context<'a> {
    pub view: &'a mut FileView,
    pub thumbs: &'a mut Thumbs,
    pub extensions: &'a HashSet<String>,
    pub sort: SortOrder,
    /// 表示中のページか
    pub current: &'a dyn Fn(&PageSource) -> bool,
    pub translated: &'a dyn Fn(&PageSource) -> bool,
}

impl FileList {
    /// 本を開いたとき。同じフォルダなら、選択もスクロールもそのままにする。
    pub fn follow_book(&mut self, book: &Book, exts: &HashSet<String>, order: SortOrder) {
        match &book.place {
            Place::Folder(dir) if self.place.as_ref() == Some(&book.place) && self.error.is_none() => self.list(dir.clone(), exts, order),
            Place::Folder(dir) => self.go(dir.clone(), exts, order),
            place => {
                self.reset(Some(place.clone()));
                self.container = Some(book.container.clone());
                self.set_items(book.pages.iter().map(|p| Item { kind: Kind::Image, page: p.clone() }).collect());
            }
        }
    }

    /// 表示するページが変わったとき。複数選んでいる間は、選択を変えない。
    pub fn follow_page(&mut self, source: &PageSource) {
        if self.selected.len() <= 1 {
            self.selected = HashSet::from([source.clone()]);
            self.anchor = Some(source.clone());
        }
        self.reveal = Some(source.clone());
    }

    /// 並び順が変わったとき。
    pub fn resort(&mut self, book: Option<&Book>, order: SortOrder) {
        let mut items = std::mem::take(&mut self.items);
        match (book, &self.place) {
            (Some(b), Some(p @ (Place::Archive(_) | Place::Loose))) if b.place == *p => {
                items = b.pages.iter().map(|p| Item { kind: Kind::Image, page: p.clone() }).collect();
            }
            _ => sort(&mut items, order),
        }
        self.set_items(items);
    }

    /// フォルダの一覧に切り替える。
    pub fn go(&mut self, dir: PathBuf, exts: &HashSet<String>, order: SortOrder) {
        self.reset(Some(Place::Folder(dir.clone())));
        self.list(dir, exts, order);
    }

    /// フォルダの中を読み直す。
    pub fn refresh(&mut self, exts: &HashSet<String>, order: SortOrder) {
        if let Some(Place::Folder(dir)) = &self.place {
            self.list(dir.clone(), exts, order);
        }
    }

    fn reset(&mut self, place: Option<Place>) {
        *self = Self { place, height: self.height, ..Self::default() };
    }

    /// 遅い場所（ネットワークなど）でも画面が止まらないよう、別スレッドで読む。
    fn list(&mut self, dir: PathBuf, exts: &HashSet<String>, order: SortOrder) {
        let (tx, rx) = channel();
        let exts = exts.clone();
        self.loading = Some(rx);
        std::thread::spawn(move || {
            let r = read_dir(&dir, &exts).map(|mut items| {
                sort(&mut items, order);
                items
            });
            let _ = tx.send(r);
        });
    }

    fn set_items(&mut self, items: Vec<Item>) {
        self.index = items.iter().enumerate().map(|(i, it)| (it.page.source.clone(), i)).collect();
        self.items = items;
        self.selected.retain(|s| self.index.contains_key(s));
    }

    /// 選ばれている画像（一覧の順）と、その置き場所。
    pub fn selected_images(&self) -> (Vec<Page>, Option<Arc<Container>>, Option<&Place>) {
        let pages = self.items.iter().filter(|i| i.kind == Kind::Image && self.selected.contains(&i.page.source)).map(|i| i.page.clone());
        (pages.collect(), self.container.clone(), self.place.as_ref())
    }

    /// 上のフォルダと、そこで選んでおくもの（今いる所）。
    fn parent(&self) -> Option<(PathBuf, Option<PathBuf>)> {
        match self.place.as_ref()? {
            Place::Folder(p) | Place::Archive(p) => Some((p.parent().filter(|d| !d.as_os_str().is_empty())?.to_path_buf(), Some(p.clone()))),
            Place::Loose => match &self.items.first()?.page.source {
                PageSource::File(p) => Some((p.parent()?.to_path_buf(), None)),
                _ => None,
            },
        }
    }

    // ---- 表示 ----

    pub fn show(&mut self, ui: &mut egui::Ui, cx: &mut Context<'_>) -> Option<Action> {
        if let Some(rx) = &self.loading {
            match rx.try_recv() {
                Ok(r) => {
                    self.loading = None;
                    self.error = r.as_ref().err().cloned();
                    self.set_items(r.unwrap_or_default());
                }
                Err(_) => ui.ctx().request_repaint_after(std::time::Duration::from_millis(15)),
            }
        }
        self.header(ui, cx);
        ui.separator();
        if let Some(e) = &self.error {
            ui.colored_label(Color32::from_rgb(230, 90, 90), e);
        }
        if self.place.is_none() {
            ui.weak(t("画像やフォルダを開くと、ここに一覧が出ます。", "Open an image or a folder to see the list here."));
        } else if self.items.is_empty() && self.error.is_none() {
            ui.weak(if self.loading.is_some() { t("読み込み中…", "Loading...") } else { t("表示できるものはありません。", "Nothing to show here.") });
        }
        self.body(ui, cx)
    }

    fn header(&mut self, ui: &mut egui::Ui, cx: &mut Context<'_>) {
        let (name, full) = match &self.place {
            Some(Place::Folder(p) | Place::Archive(p)) => (file_name(p), p.display().to_string()),
            Some(Place::Loose) => (t("選んで開いた画像", "Selected images").into(), String::new()),
            None => (t("ファイル一覧", "File list").into(), String::new()),
        };
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let images = self.items.iter().filter(|i| i.kind == Kind::Image).count();
                if images > 0 {
                    let n = self.items.iter().filter(|i| i.kind == Kind::Image && self.selected.contains(&i.page.source)).count();
                    ui.weak(if n > 1 { format!("{n}/{images}") } else { images.to_string() }).on_hover_text(t("画像の数（複数選んでいるときは 選択/全体）", "Number of images (selected/total when several are selected)"));
                }
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    let r = ui.add(egui::Label::new(egui::RichText::new(name).strong()).truncate());
                    if !full.is_empty() {
                        r.on_hover_text(full);
                    }
                });
            });
        });
        ui.horizontal(|ui| {
            let up = self.parent();
            if ui.add_enabled(up.is_some(), egui::Button::new("..").min_size(vec2(28.0, 0.0))).on_hover_text(t("上のフォルダへ", "Up one folder")).clicked() {
                if let Some((dir, from)) = up {
                    self.go(dir, cx.extensions, cx.sort);
                    if let Some(from) = from.map(PageSource::File) {
                        self.selected.insert(from.clone());
                        self.anchor = Some(from.clone());
                        self.reveal = Some(from);
                    }
                }
            }
            view_select(ui, cx.view);
        });
    }

    fn body(&mut self, ui: &mut egui::Ui, cx: &mut Context<'_>) -> Option<Action> {
        let bar = ui.spacing().scroll.allocated_width();
        let width = (ui.available_width() - bar).max(40.0);
        let grid = Grid::new(*cx.view, width);
        let rows = self.items.len().div_ceil(grid.columns);

        let mut area = egui::ScrollArea::vertical().id_salt("files").auto_shrink(false);
        // 読み直しが済むまで、項目が見つからなくても取っておく
        if let Some(i) = self.reveal.as_ref().and_then(|s| self.index.get(s)).filter(|_| self.loading.is_none() && self.height > 0.0) {
            let top = (i / grid.columns) as f32 * grid.cell.y;
            let bottom = top + grid.cell.y;
            if top < self.offset || bottom > self.offset + self.height {
                area = area.vertical_scroll_offset((top - (self.height - grid.cell.y) / 2.0).max(0.0));
            }
            self.reveal = None;
        }

        let mut clicked = None;
        let mut wanted = Vec::new();
        ui.spacing_mut().item_spacing = Vec2::ZERO;
        let out = area.show_viewport(ui, |ui, seen| {
            ui.set_height(rows as f32 * grid.cell.y);
            let origin = ui.max_rect().min;
            let first = (seen.min.y / grid.cell.y).floor().max(0.0) as usize;
            let last = ((seen.max.y / grid.cell.y).ceil().max(0.0) as usize).min(rows);
            // 見えている分に加えて、次の 1 画面分のサムネイルも用意しておく
            let ahead = (last + (last - first.min(last))).min(rows);
            for i in first * grid.columns..(ahead * grid.columns).min(self.items.len()) {
                let item = &self.items[i];
                let key = self.key(item);
                let thumb = match &key {
                    Some(k) if *cx.view != FileView::Names => Some(cx.thumbs.get(k)),
                    _ => None,
                };
                if let (Some(Thumb::Waiting), Some(key)) = (&thumb, key) {
                    let container = self.container.clone().unwrap_or_else(|| Arc::new(Container::Files));
                    wanted.push(Request { key, container, page: item.page.clone() });
                }
                if i >= last * grid.columns {
                    continue;
                }
                let rect = Rect::from_min_size(origin + grid.at(i), grid.cell);
                // ドラッグは受け付けない
                let r = ui.interact(rect, ui.scope_id().with(("file", i)), Sense::click());
                r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &item.page.entry.name));
                let look = Look {
                    selected: self.selected.contains(&item.page.source),
                    current: item.kind == Kind::Image && (cx.current)(&item.page.source),
                    translated: item.kind == Kind::Image && (cx.translated)(&item.page.source),
                    hovered: r.hovered(),
                };
                let cut = draw(ui, *cx.view, rect, item, thumb.as_ref(), look);
                if r.clicked() || r.double_clicked() {
                    clicked = Some((i, r.double_clicked()));
                }
                if cut {
                    r.on_hover_text(&item.page.entry.name);
                }
            }
        });
        self.offset = out.state.clamped_offset().y;
        self.height = out.inner_rect.height();
        if *cx.view != FileView::Names {
            cx.thumbs.want(wanted);
        }

        let hovered = ui.ctx().pointer_hover_pos().is_some_and(|p| out.inner_rect.contains(p));
        if hovered && ui.input(|i| i.modifiers.command && i.key_pressed(egui::Key::A)) {
            self.selected = self.items.iter().filter(|i| i.kind == Kind::Image).map(|i| i.page.source.clone()).collect();
        }
        let (i, double) = clicked?;
        let modifiers = ui.input(|i| i.modifiers);
        self.click(i, double, modifiers.command, modifiers.shift, cx)
    }

    fn click(&mut self, i: usize, double: bool, ctrl: bool, shift: bool, cx: &Context<'_>) -> Option<Action> {
        let item = self.items.get(i)?.clone();
        let source = item.page.source.clone();
        if shift || ctrl {
            self.select(i, ctrl, shift);
            return None;
        }
        self.select(i, false, false);
        match (item.kind, source) {
            (Kind::Image, s) => Some(Action::Show(s)),
            (Kind::Folder, PageSource::File(p)) if double => {
                self.go(p, cx.extensions, cx.sort);
                None
            }
            (Kind::Archive, PageSource::File(p)) if double => Some(Action::Open(p)),
            _ => None,
        }
    }

    fn select(&mut self, i: usize, ctrl: bool, shift: bool) {
        let source = self.items[i].page.source.clone();
        if shift {
            let from = self.anchor.as_ref().and_then(|a| self.index.get(a)).copied().unwrap_or(i);
            if !ctrl {
                self.selected.clear();
            }
            self.selected.extend(self.items[from.min(i)..=from.max(i)].iter().map(|x| x.page.source.clone()));
            return;
        }
        if !ctrl {
            self.selected = HashSet::from([source.clone()]);
        } else if !self.selected.remove(&source) {
            self.selected.insert(source.clone());
        }
        self.anchor = Some(source);
    }

    fn key(&self, item: &Item) -> Option<Key> {
        let file = match (&item.page.source, &self.place) {
            _ if item.kind != Kind::Image => return None,
            (PageSource::File(p), _) => p.clone(),
            (_, Some(Place::Archive(p))) => p.clone(),
            _ => return None,
        };
        Some(Key { file, source: item.page.source.clone(), modified: item.page.entry.modified })
    }
}

/// フォルダを先に、あとは選ばれている並び順で。
fn sort(items: &mut [Item], order: SortOrder) {
    items.sort_by(|a, b| {
        (a.kind != Kind::Folder).cmp(&(b.kind != Kind::Folder)).then_with(|| compare(&a.page.entry, &b.page.entry, order))
    });
}

fn read_dir(dir: &Path, exts: &HashSet<String>) -> Listing {
    let list = std::fs::read_dir(dir).map_err(|e| tf!("{} を開けません: {e}", "Could not open {}: {e}", dir.display()))?;
    Ok(list
        .flatten()
        .filter_map(|e| {
            // Windows では、ここで取れる情報だけならファイルを開かずに済む
            let mut meta = e.metadata().ok()?;
            if meta.file_type().is_symlink() {
                meta = std::fs::metadata(e.path()).ok()?;
            }
            let name = e.file_name().to_string_lossy().into_owned();
            let kind = if meta.is_dir() {
                if hidden(&meta) {
                    return None;
                }
                Kind::Folder
            } else {
                let ext = ext_of(&name)?;
                match ext.as_str() {
                    x if exts.contains(x) => Kind::Image,
                    x if x == "pdf" || ARCHIVE_EXTS.contains(&x) => Kind::Archive,
                    _ => return None,
                }
            };
            let entry = Entry { name, created: meta.created().ok(), modified: meta.modified().ok() };
            Some(Item { kind, page: Page { source: PageSource::File(e.path()), entry } })
        })
        .collect())
}

/// 隠しフォルダ・システムのフォルダ（ごみ箱など）か。
#[cfg(windows)]
fn hidden(meta: &std::fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    const HIDDEN: u32 = 0x2;
    const SYSTEM: u32 = 0x4;
    meta.file_attributes() & (HIDDEN | SYSTEM) != 0
}
#[cfg(not(windows))]
fn hidden(_: &std::fs::Metadata) -> bool {
    false
}

/// 項目の並べ方。
struct Grid {
    columns: usize,
    cell: Vec2,
}

impl Grid {
    fn new(view: FileView, width: f32) -> Self {
        match view {
            FileView::Thumbnails => {
                let columns = ((width / 150.0) as usize).max(1);
                Self { columns, cell: vec2(width / columns as f32, 198.0) }
            }
            FileView::List => Self { columns: 1, cell: vec2(width, 56.0) },
            FileView::Names => Self { columns: 1, cell: vec2(width, 22.0) },
        }
    }

    fn at(&self, i: usize) -> Vec2 {
        vec2((i % self.columns) as f32 * self.cell.x, (i / self.columns) as f32 * self.cell.y)
    }
}

struct Look {
    selected: bool,
    current: bool,
    translated: bool,
    hovered: bool,
}

const CURRENT: Color32 = Color32::from_rgb(245, 160, 30);

/// 1 項目を描く。名前が収まりきらなければ true。
fn draw(ui: &egui::Ui, view: FileView, rect: Rect, item: &Item, thumb: Option<&Thumb>, look: Look) -> bool {
    let p = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
    let v = ui.visuals();
    let back = rect.shrink2(vec2(2.0, 1.0));
    if look.selected {
        p.rect_filled(back, 3.0, v.selection.bg_fill);
    } else if look.hovered {
        p.rect_filled(back, 3.0, v.widgets.hovered.weak_bg_fill);
    }
    let color = if look.selected { v.strong_text_color() } else { v.text_color() };
    let name = item.page.entry.name.as_str();
    let text = |width: f32, rows: usize, center: bool| {
        let mut job = egui::text::LayoutJob::simple(name.into(), FontId::proportional(13.0), color, width);
        job.wrap.max_rows = rows;
        job.wrap.break_anywhere = true;
        if center {
            job.halign = egui::Align::Center;
        }
        p.layout_job(job)
    };
    let (picture, galley, at) = match view {
        FileView::Thumbnails => {
            let picture = Rect::from_center_size(pos2(rect.center().x, rect.top() + 72.0), Vec2::splat(128.0));
            let g = text(rect.width() - 12.0, 3, true);
            (picture, g, pos2(rect.center().x, picture.bottom() + 8.0))
        }
        FileView::List => {
            let picture = Rect::from_center_size(pos2(rect.left() + 32.0, rect.center().y), Vec2::splat(48.0));
            let g = text(rect.right() - picture.right() - 14.0, 3, false);
            let at = pos2(picture.right() + 8.0, rect.center().y - g.size().y / 2.0);
            (picture, g, at)
        }
        FileView::Names => {
            // 画像は名前だけ。フォルダと圧縮ファイルは見分けがつくように小さな印を付ける
            let picture = Rect::from_center_size(pos2(rect.left() + 16.0, rect.center().y), Vec2::splat(16.0));
            let left = if item.kind == Kind::Image { rect.left() + 8.0 } else { picture.right() + 6.0 };
            let g = text(rect.right() - left - if look.translated { 24.0 } else { 6.0 }, 1, false);
            let at = pos2(left, rect.center().y - g.size().y / 2.0);
            (picture, g, at)
        }
    };
    match (item.kind, thumb) {
        (Kind::Folder, _) => folder_icon(&p, picture),
        (Kind::Archive, _) => archive_icon(&p, picture, &ext_of(name).unwrap_or_default()),
        (Kind::Image, Some(Thumb::Ready(t))) => {
            let size = t.resolution_vec2();
            let k = (picture.width() / size.x).min(picture.height() / size.y).min(if view == FileView::List { 1.0 } else { 2.0 });
            let uv = Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0));
            p.image(t.id(), Rect::from_center_size(picture.center(), size * k), uv, Color32::WHITE);
        }
        (Kind::Image, Some(Thumb::Failed)) => {
            p.rect_stroke(picture.shrink(4.0), 2.0, Stroke::new(1.0, v.weak_text_color()), StrokeKind::Inside);
            p.text(picture.center(), Align2::CENTER_CENTER, "？", FontId::proportional(18.0), v.weak_text_color());
        }
        (Kind::Image, Some(Thumb::Waiting)) => _ = p.rect_filled(picture.shrink(4.0), 2.0, v.faint_bg_color),
        (Kind::Image, None) => {}
    }
    if look.translated {
        // 翻訳済みの印（一括保存できるもの）
        let c = match view {
            FileView::Thumbnails => picture.right_top() + vec2(-8.0, 8.0),
            FileView::List => picture.right_top() + vec2(-6.0, 8.0),
            FileView::Names => pos2(rect.right() - 14.0, rect.center().y),
        };
        p.circle_filled(c, 9.0, Color32::from_rgb(40, 130, 80));
        p.text(c, Align2::CENTER_CENTER, t("訳", "T"), FontId::proportional(11.0), Color32::WHITE);
    }
    if look.current {
        let bar = match view {
            FileView::Thumbnails => Rect::from_min_max(pos2(back.left(), back.bottom() - 3.0), back.max),
            _ => Rect::from_min_max(back.min, pos2(back.left() + 3.0, back.bottom())),
        };
        p.rect_filled(bar, 0.0, CURRENT);
    }
    let cut = galley.elided;
    p.galley(at, galley, color);
    cut
}

/// 一覧を出し入れするボタン。絵文字はフォントによって出ないので、フォルダの絵を描く。
pub fn toggle_button(ui: &mut egui::Ui, open: &mut bool) -> egui::Response {
    let response = ui.add(egui::Button::new("").selected(*open).min_size(vec2(30.0, 0.0)));
    folder_icon(ui.painter(), Rect::from_center_size(response.rect.center(), Vec2::splat(18.0)));
    if response.clicked() {
        *open = !*open;
    }
    response
}

fn folder_icon(p: &egui::Painter, r: Rect) {
    let r = Rect::from_center_size(r.center(), vec2(r.width() * 0.86, r.height() * 0.68));
    let round = r.height() * 0.08;
    let (back, front) = (Color32::from_rgb(214, 158, 46), Color32::from_rgb(250, 205, 95));
    p.rect_filled(Rect::from_min_size(r.min, vec2(r.width() * 0.42, r.height() * 0.4)), round, back);
    p.rect_filled(Rect::from_min_max(r.min + vec2(0.0, r.height() * 0.12), r.max), round, back);
    p.rect_filled(Rect::from_min_max(r.min + vec2(0.0, r.height() * 0.26), r.max), round, front);
}

fn archive_icon(p: &egui::Painter, r: Rect, ext: &str) {
    let r = Rect::from_center_size(r.center(), vec2(r.width() * 0.68, r.height() * 0.86));
    let color = if ext == "pdf" { Color32::from_rgb(200, 70, 60) } else { Color32::from_rgb(90, 120, 170) };
    p.rect_filled(r, r.height() * 0.06, Color32::from_gray(225));
    let band = Rect::from_center_size(r.center(), vec2(r.width(), r.height() * 0.36));
    p.rect_filled(band, 0.0, color);
    if r.width() > 24.0 {
        p.text(band.center(), Align2::CENTER_CENTER, ext.to_uppercase(), FontId::proportional(r.width() * 0.27), Color32::WHITE);
    }
}

/// 表示形式のプルダウン。頭に、エクスプローラーの表示メニューと同じ形の印を付ける。
fn view_select(ui: &mut egui::Ui, view: &mut FileView) {
    // 印を描く分だけ字を下げておく
    let label = |v: FileView| format!("\u{3000}  {}", v.label());
    let icon = |ui: &egui::Ui, r: Rect, v: FileView| {
        let at = Rect::from_center_size(pos2(r.left() + ui.spacing().button_padding.x + 8.0, r.center().y), Vec2::splat(14.0));
        view_icon(ui.painter(), at, v, ui.visuals().text_color());
    };
    let r = egui::ComboBox::from_id_salt("file view").width(0.0).selected_text(label(*view)).show_ui(ui, |ui| {
        for v in FileView::ALL {
            let r = ui.selectable_value(view, v, label(v));
            icon(ui, r.rect, v);
        }
    });
    icon(ui, r.response.rect, *view);
    r.response.on_hover_text(t("表示方法", "Layout"));
}

fn view_icon(p: &egui::Painter, r: Rect, v: FileView, color: Color32) {
    let s = Stroke::new(1.2, color);
    let line = |x0: f32, x1: f32, y: f32| p.line_segment([pos2(r.left() + x0, r.top() + y), pos2(r.left() + x1, r.top() + y)], s);
    let frame = |x: f32, y: f32, w: f32, h: f32| p.rect_stroke(Rect::from_min_size(r.min + vec2(x, y), vec2(w, h)), 1.5, s, StrokeKind::Inside);
    match v {
        // 特大アイコン: 大きな枠と、その下の名前
        FileView::Thumbnails => {
            frame(0.5, 0.0, 13.0, 10.5);
            line(3.0, 11.0, 13.0);
        }
        // 並べて表示: 小さな枠と、その右の名前
        FileView::List => {
            for y in [0.5, 8.0] {
                frame(0.0, y, 5.5, 5.5);
                line(8.0, 14.0, y + 2.75);
            }
        }
        // 詳細: 横線 4 本
        FileView::Names => {
            for y in [1.5, 5.2, 8.9, 12.6] {
                line(0.0, 14.0, y);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_folders_first_and_keeps_a_multiple_selection() {
        let d = std::env::temp_dir().join(format!("mv-files-{}", std::process::id()));
        std::fs::create_dir_all(d.join("z")).unwrap();
        for n in ["10.png", "2.png", "3.zip", "memo.txt", "1.png"] {
            std::fs::write(d.join(n), b"x").unwrap();
        }
        let exts = HashSet::from(["png".to_string()]);
        let mut items = read_dir(&d, &exts).unwrap();
        sort(&mut items, SortOrder::default());
        let names: Vec<&str> = items.iter().map(|i| i.page.entry.name.as_str()).collect();
        assert_eq!(names, ["z", "1.png", "2.png", "3.zip", "10.png"]);

        let mut f = FileList { place: Some(Place::Folder(d.clone())), ..Default::default() };
        f.set_items(items);
        let picked = |f: &FileList| f.selected_images().0.into_iter().map(|p| p.entry.name).collect::<Vec<_>>();
        f.select(1, false, false);
        f.select(4, false, true);
        assert_eq!(picked(&f), ["1.png", "2.png", "10.png"]);
        f.select(2, true, false);
        assert_eq!(picked(&f), ["1.png", "10.png"]);
        // ページを移っても、複数の選択は残る
        f.follow_page(&PageSource::File(d.join("2.png")));
        assert_eq!(picked(&f), ["1.png", "10.png"]);
        f.select(1, false, false);
        f.follow_page(&PageSource::File(d.join("2.png")));
        assert_eq!(picked(&f), ["2.png"]);
        assert_eq!(f.parent().unwrap().0, d.parent().unwrap());
        std::fs::remove_dir_all(d).unwrap();
    }
}
