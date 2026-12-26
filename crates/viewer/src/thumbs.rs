//! ファイル一覧のサムネイル。見えている分だけを別スレッドで作り、縮めた画像を PC に残して次から使い回す。

use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, SystemTime};

use eframe::egui::{self, ColorImage, TextureHandle, TextureOptions};
use image::{codecs::jpeg::JpegEncoder, ExtendedColorType, ImageEncoder};

use crate::book::{Container, Page, PageSource};
use crate::loader::{self, Decoders};

/// サムネイルの長い方の辺（ピクセル）
const SIDE: u32 = 256;
const WORKERS: usize = 2;
/// 画面に出せる形で覚えておく枚数（1 枚あたり最大 256 KB）
const KEEP: usize = 400;
/// 使った印（更新日時）を付け直す間隔。見るたびに書き込まないようにする
const TOUCH: Duration = Duration::from_secs(24 * 60 * 60);

/// どの画像のサムネイルか。書き換えられたファイルは作り直す。
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Key {
    /// 画像ファイル、またはそれが入っている圧縮ファイル・PDF
    pub file: PathBuf,
    pub source: PageSource,
    pub modified: Option<SystemTime>,
}

pub struct Request {
    pub key: Key,
    pub container: Arc<Container>,
    pub page: Page,
}

type Pixels = Option<([usize; 2], Vec<u8>)>;

#[derive(Default)]
struct Queue {
    waiting: Vec<Request>,
    running: Vec<Key>,
    closed: bool,
}

struct Shared {
    queue: Mutex<Queue>,
    wake: Condvar,
    decoders: Mutex<Decoders>,
    disk: DiskCache,
}

pub struct Thumbs {
    shared: Arc<Shared>,
    rx: Receiver<(Key, Pixels)>,
    /// テクスチャ（作れなかったものは None）と、最後に使った時
    ready: HashMap<Key, (Option<TextureHandle>, u64)>,
    frame: u64,
    asked: Vec<Key>,
}

pub enum Thumb {
    Ready(TextureHandle),
    Failed,
    Waiting,
}

impl Thumbs {
    pub fn new(ctx: &egui::Context, limit_mb: u32) -> Self {
        let (tx, rx) = channel();
        let shared = Arc::new(Shared {
            queue: Mutex::default(),
            wake: Condvar::new(),
            decoders: Mutex::default(),
            disk: DiskCache::new(crate::exe_dir().join("thumbnail-cache"), limit_mb),
        });
        for _ in 0..WORKERS {
            let (shared, tx, ctx) = (shared.clone(), tx.clone(), ctx.clone());
            std::thread::spawn(move || work(&shared, &tx, &ctx));
        }
        let s = shared.clone();
        std::thread::spawn(move || s.disk.trim());
        Self { shared, rx, ready: HashMap::new(), frame: 0, asked: Vec::new() }
    }

    pub fn set_decoders(&mut self, d: Decoders) {
        *self.shared.decoders.lock().unwrap() = d;
        // 読めなかったものは、新しいプラグインで試し直す
        self.ready.retain(|_, (t, _)| t.is_some());
        self.asked.clear();
    }

    /// 毎フレーム、表示の前に呼ぶ。
    pub fn receive(&mut self, ctx: &egui::Context) {
        self.frame += 1;
        while let Ok((key, px)) = self.rx.try_recv() {
            let t = px.map(|(size, px)| {
                ctx.load_texture("thumb", ColorImage::from_rgba_unmultiplied(size, &px), TextureOptions::LINEAR)
            });
            self.ready.insert(key, (t, self.frame));
        }
        if self.ready.len() > KEEP * 5 / 4 {
            let mut used: Vec<u64> = self.ready.values().map(|v| v.1).collect();
            used.sort_unstable_by(|a, b| b.cmp(a));
            let oldest = used[KEEP];
            self.ready.retain(|_, v| v.1 > oldest);
        }
    }

    pub fn get(&mut self, key: &Key) -> Thumb {
        match self.ready.get_mut(key) {
            Some((t, used)) => {
                *used = self.frame;
                t.clone().map_or(Thumb::Failed, Thumb::Ready)
            }
            None => Thumb::Waiting,
        }
    }

    /// 見えているもののうち、まだ無いものを急ぐ順に渡す。始めていない前の依頼は取り消される。
    pub fn want(&mut self, requests: Vec<Request>) {
        if self.asked.iter().eq(requests.iter().map(|r| &r.key)) {
            return;
        }
        self.asked = requests.iter().map(|r| r.key.clone()).collect();
        let mut q = self.shared.queue.lock().unwrap();
        let Queue { waiting, running, .. } = &mut *q;
        *waiting = requests;
        waiting.retain(|r| !running.contains(&r.key));
        self.shared.wake.notify_all();
    }

    /// 残してある量（バイト）
    pub fn cached_bytes(&self) -> u64 {
        self.shared.disk.used.load(Ordering::Relaxed)
    }

    pub fn set_limit(&self, mb: u32) {
        self.shared.disk.limit.store(megabytes(mb), Ordering::Relaxed);
        let s = self.shared.clone();
        std::thread::spawn(move || s.disk.trim());
    }

    pub fn clear_cache(&self) {
        let s = self.shared.clone();
        std::thread::spawn(move || s.disk.shrink(0));
    }
}

impl Drop for Thumbs {
    fn drop(&mut self) {
        self.shared.queue.lock().unwrap().closed = true;
        self.shared.wake.notify_all();
    }
}

fn work(shared: &Shared, tx: &Sender<(Key, Pixels)>, ctx: &egui::Context) {
    loop {
        let req = {
            let mut q = shared.queue.lock().unwrap();
            loop {
                if q.closed {
                    return;
                }
                if !q.waiting.is_empty() {
                    break;
                }
                q = shared.wake.wait(q).unwrap();
            }
            let r = q.waiting.remove(0);
            q.running.push(r.key.clone());
            r
        };
        // 壊れたファイルで読み込み部が落ちても、スレッドは生かしておく
        let px = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| make(shared, &req))).unwrap_or(None);
        let key = req.key;
        let sent = tx.send((key.clone(), px));
        shared.queue.lock().unwrap().running.retain(|k| *k != key);
        if sent.is_err() {
            return;
        }
        ctx.request_repaint();
    }
}

fn make(shared: &Shared, req: &Request) -> Pixels {
    let name = shared.disk.name(&req.key);
    if let Some(img) = name.as_ref().and_then(|n| shared.disk.read(n)) {
        return Some(([img.width() as usize, img.height() as usize], img.into_raw()));
    }
    let img = match (&req.page.source, &*req.container) {
        // PDF は初めから小さく描かせた方がずっと速い
        (PageSource::Pdf(i), Container::Pdf(path)) => crate::pdf::render(path, *i, SIDE as f32).ok()?,
        _ => {
            let (registry, first) = shared.decoders.lock().unwrap().clone();
            let d = loader::load(&registry, &first, &req.container, &req.page).ok()?;
            // 昔の機種のドット比は、ここでも直して見せる
            let (w, h) = d.aspect.corrected_size(d.image.width(), d.image.height());
            let size = fit(w, h);
            rgv_core::RgbaImage::from_raw(size[0], size[1], crate::layer::resize(&d.image, size)?)?
        }
    };
    let size = [img.width(), img.height()];
    // 透明部分は、画面と同じ黒に重ねる
    let rgb: Vec<u8> = img.as_raw().chunks_exact(4).flat_map(|p| [0, 1, 2].map(|c| (p[c] as u16 * p[3] as u16 / 255) as u8)).collect();
    if let Some(n) = name {
        let mut jpg = Vec::new();
        if JpegEncoder::new_with_quality(&mut jpg, 85).write_image(&rgb, size[0], size[1], ExtendedColorType::Rgb8).is_ok() {
            shared.disk.write(&n, &jpg);
        }
    }
    let rgba = rgb.chunks_exact(3).flat_map(|p| [p[0], p[1], p[2], 255]).collect();
    Some((size.map(|v| v as usize), rgba))
}

/// 縦横比を保って SIDE に収まる大きさ。小さい画像はそのまま。
fn fit(w: u32, h: u32) -> [u32; 2] {
    let long = w.max(h).max(1);
    if long <= SIDE {
        return [w, h];
    }
    let f = |v: u32| (v as u64 * SIDE as u64 / long as u64).max(1) as u32;
    [f(w), f(h)]
}

fn megabytes(mb: u32) -> u64 {
    mb as u64 * 1024 * 1024
}

/// サムネイルを残しておくフォルダ。量が上限を超えたら、長く使っていないものから消す。
struct DiskCache {
    dir: PathBuf,
    limit: AtomicU64,
    used: AtomicU64,
    trimming: Mutex<()>,
}

impl DiskCache {
    fn new(dir: PathBuf, limit_mb: u32) -> Self {
        Self { dir, limit: AtomicU64::new(megabytes(limit_mb)), used: AtomicU64::new(0), trimming: Mutex::new(()) }
    }

    /// 残すときのファイル名。場所・大きさ・更新日時から決めるので、書き換えられたファイルとは重ならない。
    fn name(&self, key: &Key) -> Option<PathBuf> {
        if self.limit.load(Ordering::Relaxed) == 0 {
            return None;
        }
        let meta = std::fs::metadata(&key.file).ok()?;
        let hash = |salt: u8| {
            let mut h = DefaultHasher::new();
            (salt, SIDE, &key.file, &key.source, meta.len(), meta.modified().ok()).hash(&mut h);
            h.finish()
        };
        let (a, b) = (hash(0), hash(1));
        Some(self.dir.join(format!("{:02x}", a >> 56)).join(format!("{a:016x}{b:016x}.jpg")))
    }

    fn read(&self, path: &Path) -> Option<image::RgbaImage> {
        let data = std::fs::read(path).ok()?;
        let img = image::load_from_memory_with_format(&data, image::ImageFormat::Jpeg).ok()?.into_rgba8();
        let old = std::fs::metadata(path).and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok());
        if old.is_some_and(|t| t > TOUCH) {
            let _ = std::fs::File::options().write(true).open(path).and_then(|f| f.set_modified(SystemTime::now()));
        }
        Some(img)
    }

    fn write(&self, path: &Path, data: &[u8]) {
        // 書けない場所に置かれていても、残せないだけで表示はできる
        let Some(dir) = path.parent() else { return };
        if std::fs::create_dir_all(dir).is_err() || std::fs::write(path, data).is_err() {
            return;
        }
        let used = self.used.fetch_add(data.len() as u64, Ordering::Relaxed) + data.len() as u64;
        if used > self.limit.load(Ordering::Relaxed) {
            self.trim();
        }
    }

    fn trim(&self) {
        self.shrink(self.limit.load(Ordering::Relaxed));
    }

    /// 今の量を数え直し、`limit` を超えていれば少し余裕ができるまで消す。
    fn shrink(&self, limit: u64) {
        let _one = self.trimming.lock().unwrap_or_else(|e| e.into_inner());
        let dirs = std::fs::read_dir(&self.dir).into_iter().flatten().flatten();
        let mut files: Vec<(SystemTime, u64, PathBuf)> = dirs
            .flat_map(|d| std::fs::read_dir(d.path()).into_iter().flatten().flatten())
            .filter(|f| f.path().extension().is_some_and(|e| e == "jpg"))
            .filter_map(|f| f.metadata().ok().map(|m| (m.modified().unwrap_or(SystemTime::UNIX_EPOCH), m.len(), f.path())))
            .collect();
        let mut used: u64 = files.iter().map(|f| f.1).sum();
        if used > limit {
            files.sort();
            for (_, len, path) in files {
                if used <= limit / 5 * 4 {
                    break;
                }
                if std::fs::remove_file(path).is_ok() {
                    used -= len;
                }
            }
        }
        self.used.store(used, Ordering::Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes() {
        assert_eq!(fit(100, 50), [100, 50]);
        assert_eq!(fit(1000, 2000), [128, 256]);
        assert_eq!(fit(100_000, 10), [256, 1]);
    }

    #[test]
    fn disk_cache_drops_the_oldest_first() {
        let dir = std::env::temp_dir().join(format!("mv-thumbs-{}", std::process::id()));
        let c = DiskCache::new(dir.clone(), 1);
        let path = |i: u32| dir.join("00").join(format!("{i}.jpg"));
        for i in 0..4 {
            c.write(&path(i), &vec![0; 250_000]);
            let t = SystemTime::now() - Duration::from_secs(1000 - i as u64);
            std::fs::File::options().write(true).open(path(i)).unwrap().set_modified(t).unwrap();
        }
        assert_eq!(c.used.load(Ordering::Relaxed), 1_000_000);
        c.write(&path(4), &vec![0; 250_000]);
        let left: Vec<bool> = (0..5).map(|i| path(i).exists()).collect();
        assert_eq!(left, [false, false, true, true, true]);
        assert_eq!(c.used.load(Ordering::Relaxed), 750_000);
        c.shrink(0);
        assert_eq!((c.used.load(Ordering::Relaxed), path(4).exists()), (0, false));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn name_follows_the_file() {
        let f = std::env::temp_dir().join(format!("mv-thumb-name-{}", std::process::id()));
        std::fs::write(&f, b"a").unwrap();
        let mut c = DiskCache::new("cache".into(), 1);
        let key = |i| Key { file: f.clone(), source: PageSource::Zip(i), modified: None };
        let first = c.name(&key(0)).unwrap();
        assert_eq!(c.name(&key(0)).unwrap(), first);
        assert_ne!(c.name(&key(1)).unwrap(), first);
        std::fs::write(&f, b"ab").unwrap();
        assert_ne!(c.name(&key(0)).unwrap(), first);
        c.limit = AtomicU64::new(0);
        assert!(c.name(&key(0)).is_none());
        std::fs::remove_file(f).unwrap();
    }
}
