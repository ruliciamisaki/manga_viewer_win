//! Susie プラグイン対応。
//!
//! プラグインは補助プログラム（`rgv-susie32.exe` / `rgv-susie64.exe`）の中で動かす。
//! - `.spi` … 32bit DLL なので 32bit の補助プログラムで読む
//! - `.sph` … 64bit DLL なので 64bit の補助プログラムで読む
//!
//! 本体はプラグイン 1 つを 1 つの [`Decoder`] として登録する。
//! 中身での判定はできないので（[`Sniff::Unknown`]）、拡張子が合うときだけ候補になる。

pub mod dib;
pub mod proto;

use std::collections::HashSet;
use std::io::{BufReader, BufWriter, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::{mpsc, Arc, Mutex, OnceLock};
use std::time::Duration;

use rgv_core::{DecodeError, Decoded, Decoder, RgbaImage, Sniff, Source};

use proto::*;
use ui_text::{t, tf};

/// 1 枚の読み込みにかけてよい時間。過ぎたら補助プログラムを止める。
const DECODE_TIMEOUT: Duration = Duration::from_secs(60);

/// 補助プログラムに画面の言語を伝える環境変数。値が "en" なら英語
pub const LANG_ENV: &str = "MANGA_VIEWER_LANG";

/// プラグインの種類（DLL のビット数）。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Bits {
    X86,
    X64,
}

impl Bits {
    pub fn label(self) -> &'static str {
        match self {
            Bits::X86 => "32bit",
            Bits::X64 => "64bit",
        }
    }
}

/// PE ヘッダの Machine から DLL のビット数を調べる。
pub fn pe_bits(data: &[u8]) -> Option<Bits> {
    if data.len() < 0x40 || &data[..2] != b"MZ" {
        return None;
    }
    let pe = u32::from_le_bytes(data[0x3c..0x40].try_into().ok()?) as usize;
    let sig = data.get(pe..pe + 6)?;
    if &sig[..4] != b"PE\0\0" {
        return None;
    }
    match u16::from_le_bytes([sig[4], sig[5]]) {
        0x014c => Some(Bits::X86),
        0x8664 => Some(Bits::X64),
        _ => None,
    }
}

/// 見つけたプラグイン 1 つ分。
#[derive(Clone, Debug)]
pub struct PluginEntry {
    pub path: PathBuf,
    /// ファイル名（設定の ON/OFF に使う）
    pub file_name: String,
    pub bits: Option<Bits>,
    /// 情報。読めなかったときは理由。
    pub info: Result<PluginInfo, String>,
}

impl PluginEntry {
    /// 画像を読むプラグイン（"00IN"）か。
    pub fn is_image_plugin(&self) -> bool {
        self.info.as_ref().is_ok_and(|i| i.api.starts_with("00IN"))
    }

    pub fn decoder_id(&self) -> String {
        format!("susie:{}", self.file_name.to_ascii_lowercase())
    }
}

// ---------------------------------------------------------------------------
// 補助プログラム

struct Proc {
    child: Arc<Mutex<Child>>,
    stdin: BufWriter<ChildStdin>,
    stdout: BufReader<ChildStdout>,
    /// 起動したときの画面の言語
    english: bool,
}

/// 補助プログラムを 1 つ持ち、必要になったら起動し、壊れたら起動し直す。
pub struct Helper {
    exe: Option<PathBuf>,
    bits: Bits,
    proc: Mutex<Option<Proc>>,
}

impl Helper {
    fn new(bits: Bits, exe: Option<PathBuf>) -> Self {
        Self { exe, bits, proc: Mutex::new(None) }
    }

    fn missing(&self) -> String {
        tf!(
            "{} 用の補助プログラム（rgv-susie{}.exe）が見つかりません",
            "The {} helper program (rgv-susie{}.exe) was not found",
            self.bits.label(),
            if self.bits == Bits::X86 { "32" } else { "64" }
        )
    }

    /// 依頼を送って返事を受け取る。時間切れや通信の失敗なら補助プログラムを止める。
    fn call<T: Send + 'static>(
        &self,
        send: impl FnOnce(&mut BufWriter<ChildStdin>) -> std::io::Result<()>,
        recv: impl FnOnce(&mut BufReader<ChildStdout>) -> std::io::Result<T> + Send + 'static,
        timeout: Duration,
    ) -> Result<T, String> {
        let exe = self.exe.as_ref().ok_or_else(|| self.missing())?;
        let mut guard = self.proc.lock().unwrap_or_else(|e| e.into_inner());
        // 画面の言語が変わっていたら、エラーの文もその言語になるように起動し直す
        if let Some(p) = guard.take_if(|p| p.english != ui_text::english()) {
            kill(&p.child);
        }
        if guard.is_none() {
            let english = ui_text::english();
            let mut cmd = Command::new(exe);
            cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null());
            cmd.env(LANG_ENV, if english { "en" } else { "ja" });
            #[cfg(windows)]
            {
                // 黒いコンソール窓を出さない（CREATE_NO_WINDOW）
                use std::os::windows::process::CommandExt;
                cmd.creation_flags(0x0800_0000);
            }
            let mut child = cmd
                .spawn()
                .map_err(|e| tf!("補助プログラムを起動できません: {e}", "Could not start the helper program: {e}"))?;
            let stdin = BufWriter::new(child.stdin.take().expect("stdin"));
            let stdout = BufReader::new(child.stdout.take().expect("stdout"));
            *guard = Some(Proc { child: Arc::new(Mutex::new(child)), stdin, stdout, english });
        }
        let mut p = guard.take().expect("proc");
        if let Err(e) = send(&mut p.stdin).and_then(|_| p.stdin.flush()) {
            kill(&p.child);
            return Err(tf!("補助プログラムへの送信に失敗しました: {e}", "Could not send data to the helper program: {e}"));
        }
        // 返事は別スレッドで待ち、時間切れなら止める
        let (tx, rx) = mpsc::channel();
        let mut stdout = p.stdout;
        std::thread::spawn(move || {
            let r = recv(&mut stdout);
            let _ = tx.send((r, stdout));
        });
        match rx.recv_timeout(timeout) {
            Ok((Ok(v), stdout)) => {
                *guard = Some(Proc { child: p.child, stdin: p.stdin, stdout, english: p.english });
                Ok(v)
            }
            Ok((Err(e), _)) => {
                kill(&p.child);
                Err(tf!("補助プログラムが応答しません（プラグインが落ちた可能性があります）: {e}", "The helper program is not responding (the plug-in may have crashed): {e}"))
            }
            Err(_) => {
                kill(&p.child);
                Err(t("プラグインの処理が時間内に終わりませんでした", "The plug-in did not finish in time").into())
            }
        }
    }
}

impl Drop for Helper {
    fn drop(&mut self) {
        if let Some(mut p) = self.proc.lock().ok().and_then(|mut g| g.take()) {
            let _ = write_u8(&mut p.stdin, CMD_QUIT).and_then(|_| p.stdin.flush());
            let _ = p.child.lock().map(|mut c| c.wait());
        }
    }
}

fn kill(child: &Arc<Mutex<Child>>) {
    if let Ok(mut c) = child.lock() {
        let _ = c.kill();
        let _ = c.wait();
    }
}

/// 補助プログラムを探す。本体と同じフォルダが基本。
/// 開発中は cargo の出力先（target/debug と target/i686-pc-windows-msvc/debug）も見る。
fn find_helper(bits: Bits) -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let dir = exe.parent()?;
    let mut cands = Vec::new();
    match bits {
        Bits::X64 => {
            cands.push(dir.join("rgv-susie64.exe"));
            if cfg!(target_pointer_width = "64") {
                cands.push(dir.join("rgv-susie.exe"));
            }
        }
        Bits::X86 => {
            cands.push(dir.join("rgv-susie32.exe"));
            // target/<profile>/rgv.exe → target/i686-pc-windows-msvc/<profile>/rgv-susie.exe
            if let (Some(profile), Some(target)) = (dir.file_name(), dir.parent()) {
                cands.push(target.join("i686-pc-windows-msvc").join(profile).join("rgv-susie.exe"));
            }
        }
    }
    cands.into_iter().find(|p| p.is_file())
}

/// 32bit と 64bit の補助プログラムの組。
pub struct Host {
    x86: Helper,
    x64: Helper,
}

impl Default for Host {
    fn default() -> Self {
        Self::new()
    }
}

impl Host {
    /// 補助プログラムを本体の近くから探して使う。
    pub fn new() -> Self {
        Self::with_helpers(find_helper(Bits::X86), find_helper(Bits::X64))
    }

    /// 補助プログラムの場所を指定する（試験用）。
    pub fn with_helpers(x86: Option<PathBuf>, x64: Option<PathBuf>) -> Self {
        Self { x86: Helper::new(Bits::X86, x86), x64: Helper::new(Bits::X64, x64) }
    }

    fn helper(&self, bits: Bits) -> &Helper {
        match bits {
            Bits::X86 => &self.x86,
            Bits::X64 => &self.x64,
        }
    }

    /// 補助プログラムがあるか。
    pub fn has_helper(&self, bits: Bits) -> bool {
        self.helper(bits).exe.is_some()
    }

    /// フォルダ内の .spi / .sph を調べる。
    pub fn scan(&self, dir: &Path) -> Vec<PluginEntry> {
        let Ok(rd) = std::fs::read_dir(dir) else { return Vec::new() };
        let mut paths: Vec<PathBuf> = rd
            .flatten()
            .map(|e| e.path())
            .filter(|p| {
                p.extension()
                    .and_then(|e| e.to_str())
                    .is_some_and(|e| e.eq_ignore_ascii_case("spi") || e.eq_ignore_ascii_case("sph"))
            })
            .collect();
        paths.sort();
        paths.into_iter().map(|p| self.inspect(&p)).collect()
    }

    fn inspect(&self, path: &Path) -> PluginEntry {
        let file_name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let bits = std::fs::read(path).ok().and_then(|d| pe_bits(&d));
        let info = match bits {
            None => Err(t("Windows の DLL ではないか、対応していない種類です", "Not a Windows DLL, or an unsupported kind").into()),
            Some(b) => {
                let p = path.to_string_lossy().into_owned();
                self.helper(b)
                    .call(
                        move |w| {
                            write_u8(w, CMD_LIST)?;
                            write_str(w, &p)
                        },
                        |r| match read_u8(r)? {
                            OK => Ok(Ok(read_info(r)?)),
                            _ => Ok(Err(read_str(r)?)),
                        },
                        Duration::from_secs(10),
                    )
                    .and_then(|r| r)
            }
        };
        PluginEntry { path: path.to_path_buf(), file_name, bits, info }
    }

    /// プラグインで読む。読めない形式なら `Ok(None)`。
    pub fn decode(&self, entry: &PluginEntry, name: &str, data: &[u8]) -> Result<Option<RgbaImage>, String> {
        let bits = entry.bits.ok_or(t("DLL の種類が判りません", "The kind of DLL is unknown"))?;
        let path = entry.path.to_string_lossy().into_owned();
        let name = name.to_owned();
        let r = self.helper(bits).call(
            |w| {
                write_u8(w, CMD_DECODE)?;
                write_str(w, &path)?;
                write_str(w, &name)?;
                write_bytes(w, data)
            },
            |r| match read_u8(r)? {
                OK => {
                    let w = read_u32(r)?;
                    let h = read_u32(r)?;
                    let px = read_bytes(r)?;
                    Ok(Ok(Some((w, h, px))))
                }
                NOT_SUPPORTED => Ok(Ok(None)),
                _ => Ok(Err(read_str(r)?)),
            },
            DECODE_TIMEOUT,
        )??;
        match r {
            None => Ok(None),
            Some((w, h, px)) => RgbaImage::from_raw(w, h, px)
                .map(Some)
                .ok_or_else(|| t("プラグインの返した画像の大きさが合いません", "The plug-in returned an image of the wrong size").into()),
        }
    }
}

// ---------------------------------------------------------------------------
// Decoder として登録する

/// `Decoder` は `&'static str` を返すので、プラグインの名前などは一度だけ確保して使い回す。
fn intern(s: &str) -> &'static str {
    static POOL: OnceLock<Mutex<HashSet<&'static str>>> = OnceLock::new();
    let mut pool = POOL.get_or_init(Default::default).lock().unwrap_or_else(|e| e.into_inner());
    if let Some(v) = pool.get(s) {
        return v;
    }
    let v: &'static str = Box::leak(s.to_owned().into_boxed_str());
    pool.insert(v);
    v
}

fn intern_list(v: &[String]) -> &'static [&'static str] {
    static POOL: OnceLock<Mutex<HashSet<&'static [&'static str]>>> = OnceLock::new();
    let list: Vec<&'static str> = v.iter().map(|s| intern(s)).collect();
    let mut pool = POOL.get_or_init(Default::default).lock().unwrap_or_else(|e| e.into_inner());
    if let Some(v) = pool.get(list.as_slice()) {
        return v;
    }
    let v: &'static [&'static str] = Box::leak(list.into_boxed_slice());
    pool.insert(v);
    v
}

/// プラグイン 1 つ分の読み込み部。
pub struct SusieDecoder {
    host: Arc<Host>,
    entry: PluginEntry,
    id: &'static str,
    name: &'static str,
    exts: &'static [&'static str],
}

impl SusieDecoder {
    /// 画像プラグインでなければ `None`。
    pub fn new(host: Arc<Host>, entry: PluginEntry) -> Option<Self> {
        if !entry.is_image_plugin() {
            return None;
        }
        let info = entry.info.as_ref().ok()?;
        let id = intern(&entry.decoder_id());
        let about = info.about.trim();
        let name = intern(&if about.is_empty() {
            format!("Susie: {}", entry.file_name)
        } else {
            format!("Susie: {} ({about})", entry.file_name)
        });
        let exts = intern_list(&info.extensions());
        Some(Self { host, entry, id, name, exts })
    }

    pub fn entry(&self) -> &PluginEntry {
        &self.entry
    }
}

impl Decoder for SusieDecoder {
    fn id(&self) -> &'static str {
        self.id
    }
    fn name(&self) -> &'static str {
        self.name
    }
    fn extensions(&self) -> &'static [&'static str] {
        self.exts
    }
    fn sniff(&self, _head: &[u8]) -> Sniff {
        Sniff::Unknown
    }
    fn decode(&self, src: &Source<'_>) -> Result<Decoded, DecodeError> {
        let name = src
            .file_name
            .map(|n| n.rsplit(['/', '\\']).next().unwrap_or(n))
            .unwrap_or("image");
        match self.host.decode(&self.entry, name, src.data) {
            Ok(Some(img)) => {
                let mut d = Decoded::new(img);
                d.warnings.push(tf!("{} で読み込みました", "Loaded with {}", self.entry.file_name));
                Ok(d)
            }
            Ok(None) => Err(DecodeError::NotThisFormat),
            Err(e) => Err(DecodeError::Unsupported(e)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_pe_machine() {
        let mut d = vec![0u8; 0x100];
        d[..2].copy_from_slice(b"MZ");
        d[0x3c] = 0x80;
        d[0x80..0x84].copy_from_slice(b"PE\0\0");
        d[0x84..0x86].copy_from_slice(&0x014cu16.to_le_bytes());
        assert_eq!(pe_bits(&d), Some(Bits::X86));
        d[0x84..0x86].copy_from_slice(&0x8664u16.to_le_bytes());
        assert_eq!(pe_bits(&d), Some(Bits::X64));
        assert_eq!(pe_bits(b"not a dll"), None);
    }

    #[test]
    fn interns() {
        assert!(std::ptr::eq(intern("abc"), intern("abc")));
        let a = intern_list(&["x".into(), "y".into()]);
        let b = intern_list(&["x".into(), "y".into()]);
        assert!(std::ptr::eq(a, b));
    }
}
