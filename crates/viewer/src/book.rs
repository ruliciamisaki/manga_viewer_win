//! 「次へ」「前へ」の対象になるページの一覧。フォルダ・ファイル群・圧縮ファイル・PDF を同じように扱う。

use std::collections::HashSet;
use std::fs::File;
use std::io::{BufReader, Read};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, SystemTime};

use mtl_core::order::{compare, Entry, SortOrder};
use rgv_archive::Archive;
use rgv_core::SiblingProvider;
use ui_text::{t, tf, Text};

/// 書庫の拡張子。"cb*" は漫画でよく使われる、中身が ZIP・RAR・7z のもの。
pub const ARCHIVE_EXTS: [&str; 8] = ["zip", "cbz", "lzh", "lha", "rar", "cbr", "7z", "cb7"];

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum PageSource {
    File(PathBuf),
    /// 展開済みの書庫の何番目か
    Memory(usize),
    /// ZIP の何番目か（必要になったときに読む）
    Zip(usize),
    /// PDF の何ページ目か（0 から）
    Pdf(usize),
}

#[derive(Clone, Debug)]
pub struct Page {
    pub source: PageSource,
    pub entry: Entry,
}

/// ページの中身の置き場所。
pub enum Container {
    Files,
    Memory(Archive),
    Zip { zip: Mutex<zip::ZipArchive<BufReader<File>>>, names: Vec<String> },
    Pdf(PathBuf),
}

/// 何を開いたか。ファイル一覧に出す場所を決める。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Place {
    /// フォルダの中の画像
    Folder(PathBuf),
    /// 圧縮ファイル・PDF
    Archive(PathBuf),
    /// 選んで開いた何枚かの画像
    Loose,
}

pub struct Book {
    pub pages: Vec<Page>,
    /// 最初に表示するページ
    pub start: usize,
    pub container: std::sync::Arc<Container>,
    /// 圧縮ファイル・PDF の名前（タイトルに出す）
    pub title: Option<String>,
    pub place: Place,
    sortable: bool,
}

impl Book {
    fn new(pages: Vec<Page>, container: Container, place: Place) -> Self {
        let title = match &place {
            Place::Archive(p) => Some(file_name(p)),
            _ => None,
        };
        let sortable = !matches!(container, Container::Pdf(_));
        Self { pages, start: 0, container: std::sync::Arc::new(container), title, place, sortable }
    }

    /// 並べ替えて、`current` にあったページの新しい位置を返す。PDF はページ順のまま。
    pub fn sort(&mut self, order: SortOrder, current: usize) -> usize {
        if !self.sortable {
            return current;
        }
        let here = self.pages.get(current).map(|p| p.source.clone());
        self.pages.sort_by(|a, b| compare(&a.entry, &b.entry, order));
        self.pages.iter().position(|p| Some(&p.source) == here.as_ref()).unwrap_or(0)
    }
}

pub const NO_IMAGES: Text = Text("表示できる画像がありません。", "There are no images to show.");

/// 開いたもの（ドロップ・ファイルを開く）から一覧を作る。時間がかかることがあるので別スレッドで呼ぶ。
pub fn open(paths: &[PathBuf], exts: &HashSet<String>, order: SortOrder) -> Result<Book, String> {
    let is_image = |n: &str| ext_of(n).is_some_and(|e| exts.contains(&e));
    let (dirs, files): (Vec<&PathBuf>, Vec<&PathBuf>) = paths.iter().partition(|p| p.is_dir());

    let mut book = match (dirs.as_slice(), files.as_slice()) {
        ([dir], []) => Book::new(list_dir(dir, &is_image)?, Container::Files, Place::Folder(dir.to_path_buf())),
        ([], [file]) => open_file(file, &is_image, order)?,
        ([_, ..], []) => return Err(t("複数のフォルダは一度に開けません。", "Only one folder can be opened at a time.").into()),
        ([_, ..], _) => return Err(t("フォルダとファイルは一度に開けません。", "Folders and files cannot be opened together.").into()),
        ([], files) => {
            if files.iter().any(|f| kind_of(f).is_some()) {
                return Err(t("圧縮ファイルと PDF は 1 つずつ開いてください。", "Please open archives and PDFs one at a time.").into());
            }
            Book::new(files.iter().map(|f| file_page(f)).collect(), Container::Files, Place::Loose)
        }
    };
    if book.pages.is_empty() {
        return Err(NO_IMAGES.get().into());
    }
    let start = book.pages.get(book.start).map(|p| p.source.clone());
    book.sort(order, 0);
    // 1 つのファイルを開いたときだけ、そのファイルから始める
    book.start = match start {
        Some(s @ PageSource::File(_)) if dirs.is_empty() && files.len() == 1 => {
            book.pages.iter().position(|p| p.source == s).unwrap_or(0)
        }
        _ => 0,
    };
    Ok(book)
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Zip,
    Lzh,
    Rar,
    SevenZip,
    Pdf,
}

/// 先頭の内容と拡張子から、圧縮ファイル・PDF の種類を判定する。
fn kind_of(path: &Path) -> Option<Kind> {
    let mut head = Vec::new();
    File::open(path).ok()?.take(1024).read_to_end(&mut head).ok()?;
    if head.starts_with(b"Rar!\x1a\x07") {
        return Some(Kind::Rar);
    }
    if head.starts_with(b"7z\xbc\xaf\x27\x1c") {
        return Some(Kind::SevenZip);
    }
    // PDF は先頭に余分なデータが付いていることがある
    if head.windows(5).any(|w| w == b"%PDF-") && (head.starts_with(b"%PDF-") || ext_of(&file_name(path)).as_deref() == Some("pdf")) {
        return Some(Kind::Pdf);
    }
    match rgv_archive::detect(&head, &file_name(path))? {
        rgv_archive::Kind::Zip => Some(Kind::Zip),
        rgv_archive::Kind::Lzh => Some(Kind::Lzh),
    }
}

fn open_file(file: &Path, is_image: &dyn Fn(&str) -> bool, order: SortOrder) -> Result<Book, String> {
    let name = file_name(file);
    let fail = |e: String| tf!("{name} を開けません: {e}", "Could not open {name}: {e}");
    let place = Place::Archive(file.to_path_buf());
    match kind_of(file) {
        Some(Kind::Pdf) => {
            let n = crate::pdf::page_count(file).map_err(fail)?;
            let pages = (0..n)
                .map(|i| Page { source: PageSource::Pdf(i), entry: plain(pdf_page_name(i), None) })
                .collect();
            Ok(Book::new(pages, Container::Pdf(file.to_path_buf()), place))
        }
        Some(Kind::Zip) => {
            let (pages, container) = open_zip(file, is_image).map_err(fail)?;
            Ok(Book::new(pages, container, place))
        }
        Some(kind) => {
            let (archive, times) = match kind {
                Kind::Rar => read_rar(file, is_image),
                Kind::SevenZip => read_7z(file, is_image),
                _ => std::fs::read(file)
                    .map_err(|e| e.to_string())
                    .and_then(|d| rgv_archive::extract(&d, rgv_archive::Kind::Lzh))
                    .map(|a| (a, Vec::new())),
            }
            .map_err(fail)?;
            let pages = archive
                .entries
                .iter()
                .enumerate()
                .filter(|(_, e)| is_page(&e.path, is_image))
                .map(|(i, e)| Page {
                    source: PageSource::Memory(i),
                    entry: plain(e.path.clone(), times.get(i).copied().flatten()),
                })
                .collect();
            Ok(Book::new(pages, Container::Memory(archive), place))
        }
        None => {
            // 1 つの画像: そのファイルがあったフォルダが対象。開いたファイルから。
            let dir = file.parent().unwrap_or(Path::new("."));
            let mut pages = list_dir(dir, is_image)?;
            let here = PageSource::File(file.to_path_buf());
            if !pages.iter().any(|p| p.source == here) {
                pages.push(file_page(file));
            }
            pages.sort_by(|a, b| compare(&a.entry, &b.entry, order));
            let start = pages.iter().position(|p| p.source == here).unwrap_or(0);
            let mut book = Book::new(pages, Container::Files, Place::Folder(dir.to_path_buf()));
            book.start = start;
            Ok(book)
        }
    }
}

/// Mac で作った書庫に混ざる、画像ではない控えのファイルは除く
fn is_page(path: &str, is_image: &dyn Fn(&str) -> bool) -> bool {
    let base = path.rsplit('/').next().unwrap_or(path);
    is_image(base) && !base.starts_with("._") && !path.starts_with("__MACOSX/")
}

/// PDF のページの名前。`i` は 0 から
pub fn pdf_page_name(i: usize) -> String {
    tf!("{}ページ", "Page {}", i + 1)
}

fn plain(name: String, modified: Option<SystemTime>) -> Entry {
    Entry { name, created: None, modified }
}

fn open_zip(file: &Path, is_image: &dyn Fn(&str) -> bool) -> Result<(Vec<Page>, Container), String> {
    let f = File::open(file).map_err(|e| e.to_string())?;
    let mut zip = zip::ZipArchive::new(BufReader::new(f)).map_err(|e| e.to_string())?;
    let mut names = Vec::with_capacity(zip.len());
    let mut pages = Vec::new();
    for i in 0..zip.len() {
        let e = zip.by_index_raw(i).map_err(|e| e.to_string())?;
        let name = rgv_archive::decode_name(e.name_raw());
        if !e.is_dir() && is_page(&name, is_image) {
            if e.encrypted() {
                return Err(t("パスワード付きの圧縮ファイルには対応していません", "Password-protected archives are not supported").into());
            }
            let t = e.last_modified().map(|t| {
                civil(t.year().into(), t.month().into(), t.day().into(), t.hour().into(), t.minute().into(), t.second().into())
            });
            pages.push(Page { source: PageSource::Zip(i), entry: plain(name.clone(), t) });
        }
        names.push(name);
    }
    Ok((pages, Container::Zip { zip: Mutex::new(zip), names }))
}

type Extracted = (Archive, Vec<Option<SystemTime>>);

fn read_7z(file: &Path, is_image: &dyn Fn(&str) -> bool) -> Result<Extracted, String> {
    let mut entries = Vec::new();
    let mut times = Vec::new();
    let mut r = sevenz_rust2::ArchiveReader::open(file, sevenz_rust2::Password::empty()).map_err(|e| e.to_string())?;
    r.for_each_entries(|e, data| {
        let path = e.name().replace('\\', "/");
        if e.is_directory() || !is_page(&path, is_image) {
            // 続けて圧縮されているので、使わないものも読み飛ばす必要がある
            std::io::copy(data, &mut std::io::sink())?;
            return Ok(true);
        }
        let mut buf = Vec::new();
        data.read_to_end(&mut buf)?;
        times.push(e.has_last_modified_date.then(|| e.last_modified_date().into()));
        entries.push(rgv_archive::Entry { path, data: buf });
        Ok(true)
    })
    .map_err(|e| e.to_string())?;
    Ok((Archive { entries }, times))
}

fn read_rar(file: &Path, is_image: &dyn Fn(&str) -> bool) -> Result<Extracted, String> {
    let mut entries = Vec::new();
    let mut times = Vec::new();
    let mut ar = unrar::Archive::new(file).open_for_processing().map_err(|e| e.to_string())?;
    while let Some(h) = ar.read_header().map_err(|e| e.to_string())? {
        let e = h.entry();
        let path = e.filename.to_string_lossy().replace('\\', "/");
        if e.is_directory() || !is_page(&path, is_image) {
            ar = h.skip().map_err(|e| e.to_string())?;
            continue;
        }
        if e.is_encrypted() {
            return Err(t("パスワード付きの圧縮ファイルには対応していません", "Password-protected archives are not supported").into());
        }
        // DOS 形式の日時
        let t = e.file_time;
        times.push(Some(civil(
            (1980 + (t >> 25)).into(),
            (t >> 21 & 15).into(),
            (t >> 16 & 31).into(),
            (t >> 11 & 31).into(),
            (t >> 5 & 63).into(),
            ((t & 31) * 2).into(),
        )));
        let (data, next) = h.read().map_err(|e| e.to_string())?;
        entries.push(rgv_archive::Entry { path, data });
        ar = next;
    }
    Ok((Archive { entries }, times))
}

/// 年月日時分秒 → SystemTime。並べ替えに使うだけなので時差は考えない。
fn civil(y: u64, m: u64, d: u64, h: u64, min: u64, s: u64) -> SystemTime {
    let (y, m) = if m <= 2 { (y - 1, m + 9) } else { (y, m - 3) };
    let days = y * 365 + y / 4 - y / 100 + y / 400 + (m * 153 + 2) / 5 + d.max(1) - 1 - 719_468;
    SystemTime::UNIX_EPOCH + Duration::from_secs(days * 86400 + h * 3600 + min * 60 + s)
}

fn list_dir(dir: &Path, is_image: &dyn Fn(&str) -> bool) -> Result<Vec<Page>, String> {
    Ok(std::fs::read_dir(dir)
        .map_err(|e| tf!("{} を開けません: {e}", "Could not open {}: {e}", dir.display()))?
        .flatten()
        .filter(|e| is_image(&e.file_name().to_string_lossy()) && e.path().is_file())
        .map(|e| file_page(&e.path()))
        .collect())
}

fn file_page(path: &Path) -> Page {
    let meta = std::fs::metadata(path).ok();
    Page {
        source: PageSource::File(path.to_path_buf()),
        entry: Entry {
            name: file_name(path),
            created: meta.as_ref().and_then(|m| m.created().ok()),
            modified: meta.as_ref().and_then(|m| m.modified().ok()),
        },
    }
}

pub fn file_name(path: &Path) -> String {
    path.file_name().map_or_else(|| path.display().to_string(), |n| n.to_string_lossy().into_owned())
}

pub fn ext_of(name: &str) -> Option<String> {
    name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase())
}

/// ZIP の中の 1 ファイルを読む。
pub fn read_zip(zip: &Mutex<zip::ZipArchive<BufReader<File>>>, index: usize) -> Result<Vec<u8>, String> {
    let mut z = zip.lock().unwrap_or_else(|e| e.into_inner());
    let mut f = z.by_index(index).map_err(|e| e.to_string())?;
    let mut buf = Vec::new();
    f.read_to_end(&mut buf).map_err(|e| e.to_string())?;
    Ok(buf)
}

/// ZIP の中で、同じフォルダにある関連ファイル。
pub struct ZipSiblings<'a> {
    pub zip: &'a Mutex<zip::ZipArchive<BufReader<File>>>,
    pub names: &'a [String],
    pub index: usize,
}

impl SiblingProvider for ZipSiblings<'_> {
    fn read_sibling(&self, file_name: &str) -> Option<Vec<u8>> {
        let dir = self.names[self.index].rsplit_once('/').map_or("", |(d, _)| d);
        let want = if dir.is_empty() { file_name.to_string() } else { format!("{dir}/{file_name}") };
        let i = self.names.iter().position(|n| n.eq_ignore_ascii_case(&want))?;
        read_zip(self.zip, i).ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mtl_core::order::SortKey;
    use std::io::Write;

    fn exts() -> HashSet<String> {
        ["png", "mag"].iter().map(|s| s.to_string()).collect()
    }
    fn names(b: &Book) -> Vec<&str> {
        b.pages.iter().map(|p| p.entry.name.as_str()).collect()
    }
    fn temp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("mv-book-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        d
    }
    const DESC: SortOrder = SortOrder { key: SortKey::Name, descending: true };

    #[test]
    fn folder_and_single_file() {
        let d = temp("dir");
        for n in ["p10.png", "p2.png", "p1.PNG", "memo.txt"] {
            std::fs::write(d.join(n), b"x").unwrap();
        }
        let b = open(&[d.clone()], &exts(), SortOrder::default()).unwrap();
        assert_eq!((names(&b), b.start), (vec!["p1.PNG", "p2.png", "p10.png"], 0));
        // フォルダは先頭から、ファイルはそのファイルから
        let b = open(&[d.clone()], &exts(), DESC).unwrap();
        assert_eq!((names(&b)[0], b.start), ("p10.png", 0));
        let mut b = open(&[d.join("p2.png")], &exts(), SortOrder::default()).unwrap();
        assert_eq!((b.pages.len(), b.start), (3, 1));
        assert_eq!(b.sort(DESC, 0), 2);
        assert!(open(&[d.clone(), d.join("p2.png")], &exts(), DESC).is_err());
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn zip_is_read_on_demand() {
        let d = temp("zip");
        let p = d.join("a.cbz");
        let mut w = zip::ZipWriter::new(File::create(&p).unwrap());
        let opt = zip::write::SimpleFileOptions::default();
        for n in ["b/2.png", "b/10.png", "b/note.txt", "__MACOSX/b/._2.png"] {
            w.start_file(n, opt).unwrap();
            w.write_all(n.as_bytes()).unwrap();
        }
        w.finish().unwrap();
        let b = open(&[p], &exts(), SortOrder::default()).unwrap();
        assert_eq!(names(&b), ["b/2.png", "b/10.png"]);
        let Container::Zip { zip, names } = &*b.container else { panic!() };
        assert_eq!(read_zip(zip, 1).unwrap(), b"b/10.png");
        let sib = ZipSiblings { zip, names, index: 0 };
        assert_eq!(sib.read_sibling("NOTE.TXT").unwrap(), b"b/note.txt");
        drop(b);
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn civil_dates() {
        let s = |t: SystemTime| t.duration_since(SystemTime::UNIX_EPOCH).unwrap().as_secs();
        assert_eq!(s(civil(1970, 1, 1, 0, 0, 0)), 0);
        assert_eq!(s(civil(2024, 2, 29, 12, 34, 56)), 1_709_210_096);
    }
}
