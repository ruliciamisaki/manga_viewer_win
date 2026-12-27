//! 翻訳済画像の保存。元の画像に訳文を重ねて書き出す。

use std::collections::HashSet;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver};
use std::sync::Arc;

use rgv_core::RgbaImage;
use rgv_formats::save::SaveFormat;

use crate::book::{Container, Page, PageSource};
use crate::loader::{self, Decoders};
use crate::settings::BulkFormat;
use ui_text::t;

/// 元の画像に訳文を重ねる。重ねる画像の大きさが違うときは、元の画像に合わせる。
pub fn compose(base: &RgbaImage, overlay: &RgbaImage) -> Option<RgbaImage> {
    let size = [base.width(), base.height()];
    let resized;
    let over = if [overlay.width(), overlay.height()] == size {
        overlay.as_raw()
    } else {
        resized = crate::layer::resize(overlay, size)?;
        &resized
    };
    let mut out = base.as_raw().to_vec();
    for (b, o) in out.chunks_exact_mut(4).zip(over.chunks_exact(4)) {
        match o[3] {
            0 => {}
            255 => b.copy_from_slice(o),
            a => {
                let (oa, ba) = (a as u32 * 255, b[3] as u32 * (255 - a as u32));
                let sum = oa + ba;
                for c in 0..3 {
                    b[c] = ((o[c] as u32 * oa + b[c] as u32 * ba + sum / 2) / sum) as u8;
                }
                b[3] = ((sum + 127) / 255) as u8;
            }
        }
    }
    RgbaImage::from_raw(size[0], size[1], out)
}

/// 拡張子に合う保存形式。書き出せないもの・色数の限られるものは None。
pub fn format_of(ext: &str) -> Option<SaveFormat> {
    Some(match ext.to_ascii_lowercase().as_str() {
        "png" => SaveFormat::Png,
        "jpg" | "jpeg" | "jpe" | "jfif" => SaveFormat::Jpeg,
        "bmp" => SaveFormat::Bmp,
        "webp" => SaveFormat::WebP,
        "tif" | "tiff" => SaveFormat::Tiff,
        _ => return None,
    })
}

/// ページの名前を (拡張子を除いた名前, 拡張子) に分ける。PDF のページは「本の名前_p003」とする。
pub fn split_name(page: &Page, book: Option<&str>) -> (String, String) {
    if let PageSource::Pdf(i) = page.source {
        let book = book.map_or("page", |b| b.rsplit_once('.').map_or(b, |(s, _)| s));
        return (format!("{book}_p{:03}", i + 1), String::new());
    }
    let base = page.entry.name.rsplit(['/', '\\']).next().unwrap_or_default();
    match base.rsplit_once('.') {
        Some((s, e)) if !s.is_empty() => (s.into(), e.into()),
        _ => (base.into(), String::new()),
    }
}

/// 名前の後ろに付ける文字に、ファイル名に使えない文字が無いか。
pub fn bad_char(suffix: &str) -> Option<char> {
    suffix.chars().find(|c| c.is_control() || r#"\/:*?"<>|"#.contains(*c))
}

/// 保存する 1 枚。
pub struct Item {
    pub page: Page,
    pub container: Arc<Container>,
    /// 圧縮ファイル・PDF の名前
    pub book: Option<String>,
    /// 保存先のフォルダ
    pub dir: PathBuf,
    /// 訳文の透明 PNG
    pub overlay: Vec<u8>,
}

pub struct Options {
    pub suffix: String,
    pub format: BulkFormat,
    pub overwrite: bool,
}

/// 保存する名前と形式を決める。1 回の保存の中で名前が重なったら番号を付ける。
fn target(item: &Item, o: &Options, taken: &mut HashSet<PathBuf>) -> (PathBuf, SaveFormat) {
    let (stem, ext) = split_name(&item.page, item.book.as_deref());
    let (format, ext) = match o.format {
        BulkFormat::Same => format_of(&ext).map_or((SaveFormat::Png, "png".to_string()), |f| (f, ext)),
        BulkFormat::Png => (SaveFormat::Png, "png".into()),
        BulkFormat::Jpeg => (SaveFormat::Jpeg, "jpg".into()),
    };
    // Windows では大文字と小文字だけが違う名前も同じファイルになる
    let fold = |p: &Path| PathBuf::from(p.to_string_lossy().to_lowercase());
    let mut path = item.dir.join(format!("{stem}{}.{ext}", o.suffix));
    let mut n = 2;
    while !taken.insert(fold(&path)) {
        path = item.dir.join(format!("{stem}{} ({n}).{ext}", o.suffix));
        n += 1;
    }
    (path, format)
}

/// 書き出す。`overwrite` でなければ、すでにあるファイルには触れない。
pub fn write(img: &RgbaImage, format: SaveFormat, path: &Path, overwrite: bool) -> Result<(), String> {
    let mut data = Vec::new();
    if format == SaveFormat::Jpeg && img.as_raw().chunks_exact(4).any(|p| p[3] != 255) {
        // JPEG は透明にできないので、画面と同じ黒に重ねる
        let px = img.as_raw().chunks_exact(4).flat_map(|p| [0, 1, 2, 3].map(|c| if c == 3 { 255 } else { (p[c] as u16 * p[3] as u16 / 255) as u8 }));
        let flat = RgbaImage::from_raw(img.width(), img.height(), px.collect()).ok_or(t("画素数が合いません", "The pixel count does not match"))?;
        rgv_formats::save::save(&flat, format, &mut data)?;
    } else {
        rgv_formats::save::save(img, format, &mut data)?;
    }
    let mut open = std::fs::File::options();
    open.write(true);
    if overwrite { open.create(true).truncate(true) } else { open.create_new(true) };
    open.open(path).and_then(|mut f| f.write_all(&data)).map_err(|e| e.to_string())
}

pub enum Event {
    Progress(usize),
    Done(Report),
}

#[derive(Default)]
pub struct Report {
    pub saved: usize,
    /// 同じ名前のファイルがあって見送った枚数
    pub existing: usize,
    pub failed: Vec<String>,
}

/// 別スレッドで順に保存する。
pub fn start(items: Vec<Item>, o: Options, decoders: Decoders, ctx: eframe::egui::Context) -> Receiver<Event> {
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        let (mut report, mut taken) = (Report::default(), HashSet::new());
        for (i, item) in items.iter().enumerate() {
            let (path, format) = target(item, &o, &mut taken);
            if tx.send(Event::Progress(i + 1)).is_err() {
                return;
            }
            ctx.request_repaint();
            if path.exists() && !o.overwrite {
                report.existing += 1;
                continue;
            }
            let result = if matches!(&item.page.source, PageSource::File(p) if same_file(p, &path)) {
                Err(t("元の画像と同じ名前になります", "The name would be the same as the original image").to_string())
            } else {
                std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    let base = loader::load(&decoders.0, &decoders.1, &item.container, &item.page)?.image;
                    let over = crate::translate::decode_overlay(&item.overlay).ok_or(t("訳文の画像を読めません", "Could not read the translation image"))?;
                    write(&compose(&base, &over).ok_or(t("訳文を重ねられません", "Could not overlay the translation"))?, format, &path, o.overwrite)
                }))
                .unwrap_or_else(|_| Err(t("保存中に問題が起きました", "Something went wrong while saving").into()))
            };
            match result {
                Ok(()) => report.saved += 1,
                Err(e) => report.failed.push(format!("{}: {e}", item.page.entry.name)),
            }
        }
        let _ = tx.send(Event::Done(report));
        ctx.request_repaint();
    });
    rx
}

/// 書き込み先が元の画像そのものか。
pub fn same_file(a: &Path, b: &Path) -> bool {
    a == b || matches!((a.canonicalize(), b.canonicalize()), (Ok(x), Ok(y)) if x == y)
}

#[cfg(test)]
mod tests {
    use super::*;
    use mtl_core::order::Entry;

    fn item(name: &str, source: PageSource, dir: &Path) -> Item {
        let page = Page { source, entry: Entry { name: name.into(), created: None, modified: None } };
        Item { page, container: Arc::new(Container::Files), book: Some("本.pdf".into()), dir: dir.into(), overlay: Vec::new() }
    }

    #[test]
    fn blends_over_the_page() {
        let base = RgbaImage::from_raw(3, 1, vec![100, 100, 100, 255, 100, 100, 100, 255, 9, 9, 9, 0]).unwrap();
        let over = RgbaImage::from_raw(3, 1, vec![0, 0, 0, 0, 200, 200, 200, 128, 50, 60, 70, 255]).unwrap();
        let out = compose(&base, &over).unwrap();
        assert_eq!(out.as_raw()[..4], [100, 100, 100, 255]);
        assert_eq!(out.as_raw()[4..8], [150, 150, 150, 255]);
        assert_eq!(out.as_raw()[8..], [50, 60, 70, 255]);
    }

    #[test]
    fn names() {
        let d = Path::new("d");
        let o = |suffix: &str, format| Options { suffix: suffix.into(), format, overwrite: false };
        let mut taken = HashSet::new();
        let mut t = |i: Item, o: &Options| {
            let (p, f) = target(&i, o, &mut taken);
            (p.file_name().unwrap().to_string_lossy().into_owned(), f)
        };
        let same = o("_翻訳", BulkFormat::Same);
        assert_eq!(t(item("a.JPG", PageSource::Zip(0), d), &same), ("a_翻訳.JPG".into(), SaveFormat::Jpeg));
        assert_eq!(t(item("x/A.jpg", PageSource::Zip(1), d), &same), ("A_翻訳 (2).jpg".into(), SaveFormat::Jpeg));
        assert_eq!(t(item("b.v1.mag", PageSource::Zip(2), d), &same), ("b.v1_翻訳.png".into(), SaveFormat::Png));
        assert_eq!(t(item("3ページ", PageSource::Pdf(2), d), &same), ("本_p003_翻訳.png".into(), SaveFormat::Png));
        assert_eq!(t(item("a.png", PageSource::Zip(3), d), &o("-ja", BulkFormat::Jpeg)), ("a-ja.jpg".into(), SaveFormat::Jpeg));
        assert_eq!((bad_char("_翻訳"), bad_char("a/b")), (None, Some('/')));
    }

    #[test]
    fn never_touches_existing_files_unless_told() {
        let p = std::env::temp_dir().join(format!("mv-save-{}.png", std::process::id()));
        std::fs::write(&p, b"old").unwrap();
        let img = RgbaImage::from_raw(1, 1, vec![1, 2, 3, 255]).unwrap();
        assert!(write(&img, SaveFormat::Png, &p, false).is_err());
        assert_eq!(std::fs::read(&p).unwrap(), b"old");
        write(&img, SaveFormat::Png, &p, true).unwrap();
        assert!(std::fs::read(&p).unwrap().starts_with(b"\x89PNG"));
        std::fs::remove_file(p).unwrap();
    }
}
