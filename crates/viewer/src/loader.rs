//! ページの読み込みを別スレッドで行う。

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Condvar, Mutex};

use rgv_core::{DecodeError, Decoded, Registry, SiblingProvider, Source};

use crate::book::{file_name, read_zip, Container, Page, PageSource, ZipSiblings};
use ui_text::{t, tf};

/// 読み込み部の一覧と、Susie プラグインを先に試す内蔵の読み込み部（id）
pub type Decoders = (Arc<Registry>, Arc<HashSet<String>>);

const WORKERS: usize = 3;

pub struct Loaded {
    /// どの一覧のページか（開き直した後に届いた古い結果を捨てるため）
    pub book: u64,
    pub source: PageSource,
    pub result: Result<Decoded, String>,
}

pub struct Request {
    pub book: u64,
    pub container: Arc<Container>,
    pub page: Page,
}

#[derive(Default)]
struct Queue {
    waiting: Vec<Request>,
    running: Vec<(u64, PageSource)>,
    closed: bool,
}

struct Shared {
    queue: Mutex<Queue>,
    wake: Condvar,
    decoders: Mutex<Decoders>,
}

pub struct Loader {
    shared: Arc<Shared>,
    rx: Receiver<Loaded>,
}

impl Loader {
    pub fn new(ctx: &eframe::egui::Context) -> Self {
        let (tx, rx) = channel();
        let shared = Arc::new(Shared {
            queue: Mutex::default(),
            wake: Condvar::new(),
            decoders: Mutex::default(),
        });
        for _ in 0..WORKERS {
            let (shared, tx, ctx) = (shared.clone(), tx.clone(), ctx.clone());
            std::thread::spawn(move || work(&shared, &tx, &ctx));
        }
        Self { shared, rx }
    }

    /// 読み込み部の一覧と優先順位を入れ替える（次の読み込みから使われる）。
    pub fn set_decoders(&mut self, d: Decoders) {
        *self.shared.decoders.lock().unwrap() = d;
    }

    /// 読み込んでほしいページを、急ぐ順に渡す。まだ始めていない前の依頼は取り消される。
    pub fn want(&self, requests: Vec<Request>) {
        let mut q = self.shared.queue.lock().unwrap();
        q.waiting = requests;
        let Queue { waiting, running, .. } = &mut *q;
        waiting.retain(|r| !running.iter().any(|(b, s)| *b == r.book && *s == r.page.source));
        self.shared.wake.notify_all();
    }

    pub fn poll(&self) -> Option<Loaded> {
        self.rx.try_recv().ok()
    }
}

impl Drop for Loader {
    fn drop(&mut self) {
        self.shared.queue.lock().unwrap().closed = true;
        self.shared.wake.notify_all();
    }
}

fn work(shared: &Shared, tx: &Sender<Loaded>, ctx: &eframe::egui::Context) {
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
            q.running.push((r.book, r.page.source.clone()));
            r
        };
        let (registry, first) = shared.decoders.lock().unwrap().clone();
        // 壊れたファイルで読み込み部が落ちても、スレッドは生かしておく
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            load(&registry, &first, &req.container, &req.page)
        }))
        .unwrap_or_else(|_| Err(t("読み込み中に問題が起きました（ファイルが壊れている可能性があります）", "Something went wrong while loading (the file may be damaged)").into()));
        let source = req.page.source;
        let sent = tx.send(Loaded { book: req.book, source: source.clone(), result });
        shared.queue.lock().unwrap().running.retain(|(b, s)| !(*b == req.book && *s == source));
        if sent.is_err() {
            return;
        }
        ctx.request_repaint();
    }
}

pub fn load(
    registry: &Registry,
    plugin_first: &HashSet<String>,
    container: &Container,
    page: &Page,
) -> Result<Decoded, String> {
    match (&page.source, container) {
        (PageSource::File(path), _) => {
            let data = std::fs::read(path).map_err(|e| tf!("読めません: {e}", "Could not read the file: {e}"))?;
            let siblings = DirSiblings { dir: path.parent().map(Path::to_path_buf) };
            decode(registry, plugin_first, &Source::new(&data).with_name(&file_name(path)).with_siblings(&siblings))
        }
        (PageSource::Memory(i), Container::Memory(ar)) => {
            let entry = ar.entries.get(*i).ok_or(t("書庫の項目がありません", "The item is missing from the archive"))?;
            let siblings = ar.siblings_of(entry);
            decode(registry, plugin_first, &Source::new(&entry.data).with_name(&entry.path).with_siblings(&siblings))
        }
        (PageSource::Zip(i), Container::Zip { zip, names }) => {
            let data = read_zip(zip, *i)?;
            let siblings = ZipSiblings { zip, names, index: *i };
            decode(registry, plugin_first, &Source::new(&data).with_name(&names[*i]).with_siblings(&siblings))
        }
        (PageSource::Pdf(i), Container::Pdf(path)) => crate::pdf::render(path, *i, crate::pdf::LONG_SIDE).map(Decoded::new),
        _ => Err(t("ページの置き場所が合いません", "The page's location does not match").into()),
    }
}

/// 有望な順（優先設定を反映）に試し、最初に読めた結果を返す。
/// 内蔵で読めなければ、拡張子の合う Susie プラグインへ自動で回る。
fn decode(registry: &Registry, plugin_first: &HashSet<String>, src: &Source<'_>) -> Result<Decoded, String> {
    let mut cands = registry.candidates(src);
    crate::plugins::apply_priority(&mut cands, plugin_first);
    let mut errors: Vec<String> = Vec::new();
    for d in cands {
        match d.decode(src) {
            Ok(v) => return Ok(v),
            Err(DecodeError::NotThisFormat) => {}
            Err(e) => errors.push(format!("{}: {e}", d.name())),
        }
    }
    if errors.is_empty() {
        Err(DecodeError::NotThisFormat.to_string())
    } else {
        Err(errors.join("\n"))
    }
}

/// 同じフォルダの関連ファイル（大文字小文字は区別しない）。
struct DirSiblings {
    dir: Option<PathBuf>,
}

impl SiblingProvider for DirSiblings {
    fn read_sibling(&self, file_name: &str) -> Option<Vec<u8>> {
        let dir = self.dir.as_ref()?;
        if let Ok(d) = std::fs::read(dir.join(file_name)) {
            return Some(d);
        }
        std::fs::read_dir(dir)
            .ok()?
            .flatten()
            .find(|e| e.file_name().to_string_lossy().eq_ignore_ascii_case(file_name))
            .and_then(|e| std::fs::read(e.path()).ok())
    }
}
