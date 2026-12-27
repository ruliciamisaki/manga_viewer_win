//! 翻訳エンジン（engine フォルダの JavaScript。Tesseract.js・吹き出しの検出・訳文の描画）との通信。
//! Windows では画面に出さない WebView2 の中で動かす。初めて翻訳するときに起動する。

use std::collections::HashMap;
use std::sync::mpsc::{channel, Sender};
use std::sync::{Arc, Mutex};

use mtl_core::job::Ticket;
use mtl_core::protocol::{Command, Reply, ReplyBody};
use ui_text::{t, Text};

pub const CANCELLED: Text = Text("中止しました", "Stopped");

type Send = Box<dyn Fn(String) + std::marker::Send>;

#[derive(Default)]
struct State {
    out: Option<Send>,
    pending: HashMap<u64, Sender<ReplyBody>>,
    /// 起動できなかった・落ちた理由
    failure: Option<String>,
}

#[derive(Clone, Default)]
pub struct Engine(Arc<Mutex<State>>);

impl Engine {
    /// 命令を送って返事を待つ。中止されたら、途中でもすぐに Err で戻る。
    pub fn call(&self, ticket: &Ticket, id: u64, cmd: &Command) -> Result<ReplyBody, String> {
        let (tx, rx) = channel();
        {
            let mut st = self.0.lock().unwrap();
            // abort() は中止の印を付けてからこのロックを取るので、ここを過ぎた命令は必ず abort の対象になる
            if ticket.is_cancelled() {
                return Err(CANCELLED.get().into());
            }
            if st.out.is_none() {
                st.failure = None;
                st.out = Some(self.start());
            }
            st.pending.insert(id, tx);
            if let Some(out) = &st.out {
                out(serde_json::to_string(cmd).map_err(|e| e.to_string())?);
            }
        }
        match rx.recv() {
            Ok(r) if r.ok => Ok(r),
            Ok(r) => Err(r.error.unwrap_or_else(|| t("翻訳エンジンで問題が起きました", "Something went wrong in the translation engine").into())),
            Err(_) if ticket.is_cancelled() => Err(CANCELLED.get().into()),
            Err(_) => Err(self.0.lock().unwrap().failure.clone().unwrap_or_else(|| CANCELLED.get().into())),
        }
    }

    /// 返事の要らない命令を送る。
    pub fn post(&self, cmd: &Command) {
        if let (Some(out), Ok(s)) = (&self.0.lock().unwrap().out, serde_json::to_string(cmd)) {
            out(s);
        }
    }

    /// 実行中の処理をすべて止める。
    pub fn abort(&self) {
        let mut st = self.0.lock().unwrap();
        if st.pending.is_empty() {
            return;
        }
        st.pending.clear();
        if let (Some(out), Ok(s)) = (&st.out, serde_json::to_string(&Command::Abort)) {
            out(s);
        }
    }

    fn start(&self) -> Send {
        let (a, b) = (self.clone(), self.clone());
        host::start(
            move |json| {
                if let Ok(Reply::Result(r)) = serde_json::from_str(&json) {
                    if let Some(tx) = a.0.lock().unwrap().pending.remove(&r.id) {
                        let _ = tx.send(r);
                    }
                }
            },
            move |why| {
                let mut st = b.0.lock().unwrap();
                st.failure = Some(why);
                st.out = None; // 次の翻訳で起動し直す
                st.pending.clear();
            },
        )
    }
}

fn engine_dir() -> std::path::PathBuf {
    crate::exe_dir().join("engine")
}

#[cfg(windows)]
mod host {
    use std::cell::Cell;
    use std::rc::Rc;
    use std::sync::mpsc::{channel, Receiver};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicU32, Ordering};

    use ui_text::{t, tf};
    use webview2_com::Microsoft::Web::WebView2::Win32::*;
    use webview2_com::{
        take_pwstr, CoreWebView2EnvironmentOptions, CreateCoreWebView2ControllerCompletedHandler,
        CreateCoreWebView2EnvironmentCompletedHandler, ProcessFailedEventHandler, WebMessageReceivedEventHandler,
    };
    use windows::core::{w, Interface, HSTRING, PWSTR};
    use windows::Win32::Foundation::{E_POINTER, HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM};
    use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::System::Threading::GetCurrentThreadId;
    use windows::Win32::UI::WindowsAndMessaging::*;

    /// engine フォルダを見せる仮のアドレス。".example" は実在しないと決まっているので外には出ない
    const HOST: &str = "mtl.example";

    pub fn start(
        on_message: impl Fn(String) + Send + 'static,
        on_fail: impl FnOnce(String) + Send + 'static,
    ) -> super::Send {
        let (tx, rx) = channel::<String>();
        let thread = Arc::new(AtomicU32::new(0));
        let id = thread.clone();
        std::thread::spawn(move || {
            let why = match run(rx, on_message, &id) {
                Ok(()) => t("翻訳エンジン（WebView2）が止まりました。もう一度翻訳してください", "The translation engine (WebView2) stopped. Please translate again").to_string(),
                Err(e) => e,
            };
            on_fail(why);
        });
        Box::new(move |s| {
            let _ = tx.send(s);
            // メッセージ待ちを起こす。0 はまだ起動中で、その場合は起動後にまとめて送られる
            let t = thread.load(Ordering::SeqCst);
            if t != 0 {
                unsafe {
                    let _ = PostThreadMessageW(t, WM_APP, WPARAM(0), LPARAM(0));
                }
            }
        })
    }

    /// 自分のスレッドのメッセージ待ちを起こす。通知が GetMessageW の中で届いても、続きを確実に動かすため
    fn wake() {
        unsafe {
            let _ = PostThreadMessageW(GetCurrentThreadId(), WM_APP, WPARAM(0), LPARAM(0));
        }
    }

    unsafe extern "system" fn window_proc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
        DefWindowProcW(h, m, w, l)
    }

    fn run(rx: Receiver<String>, on_message: impl Fn(String) + 'static, thread: &AtomicU32) -> Result<(), String> {
        let dir = super::engine_dir();
        if !dir.join("engine.html").is_file() {
            return Err(tf!("翻訳エンジンのファイルがありません: {}", "The translation engine's files are missing: {}", dir.display()));
        }
        // 閲覧データの置き場所。本体と同じ場所に書けなければ一時フォルダを使う
        let mut data = crate::exe_dir().join("webview-data");
        if std::fs::create_dir_all(&data).is_err() {
            data = std::env::temp_dir().join("MangaViewer-webview");
        }
        let broken = |e: windows::core::Error| tf!("翻訳エンジン（WebView2）の準備に失敗しました: {e}", "Could not prepare the translation engine (WebView2): {e}");
        unsafe {
            CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok().map_err(broken)?;
            let hwnd = hidden_window().map_err(broken)?;
            let env = environment(&HSTRING::from(data.as_path())).map_err(|e| {
                tf!("Microsoft Edge WebView2 ランタイムを使えないため、翻訳できません。Microsoft のサイトから「WebView2 ランタイム」を入れてください。（{e}）", "Translation needs the Microsoft Edge WebView2 Runtime, which is not available. Please install the \"WebView2 Runtime\" from Microsoft's website. ({e})")
            })?;
            let controller = controller(&env, hwnd).map_err(|e| tf!("翻訳エンジン（WebView2）を起動できません: {e}", "Could not start the translation engine (WebView2): {e}"))?;
            let ready = Rc::new(Cell::new(false));
            let failed = Rc::new(Cell::new(false));
            let view = prepare(&controller, &dir, on_message, ready.clone(), failed.clone()).map_err(broken)?;

            thread.store(GetCurrentThreadId(), Ordering::SeqCst);
            let mut msg = MSG::default();
            loop {
                if ready.get() {
                    while let Ok(s) = rx.try_recv() {
                        view.PostWebMessageAsJson(&HSTRING::from(s)).map_err(broken)?;
                    }
                }
                if failed.get() || GetMessageW(&mut msg, None, 0, 0).0 <= 0 {
                    break;
                }
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            thread.store(0, Ordering::SeqCst);
            let _ = controller.Close();
            let _ = DestroyWindow(hwnd);
        }
        Ok(())
    }

    unsafe fn hidden_window() -> windows::core::Result<HWND> {
        let instance = HINSTANCE(GetModuleHandleW(None)?.0);
        let class = WNDCLASSW {
            lpfnWndProc: Some(window_proc),
            lpszClassName: w!("MangaViewerEngine"),
            hInstance: instance,
            ..Default::default()
        };
        // 起動し直したときは登録済みなので失敗してよい
        RegisterClassW(&class);
        CreateWindowExW(
            WS_EX_TOOLWINDOW,
            w!("MangaViewerEngine"),
            w!("MangaViewerEngine"),
            WS_POPUP,
            0,
            0,
            800,
            600,
            None,
            None,
            Some(instance),
            None,
        )
    }

    unsafe fn environment(data: &HSTRING) -> Result<ICoreWebView2Environment, webview2_com::Error> {
        let options = CoreWebView2EnvironmentOptions::default();
        // 見えない窓だからといって処理を遅らせないようにする
        options.set_additional_browser_arguments(
            "--disable-background-timer-throttling --disable-renderer-backgrounding --disable-backgrounding-occluded-windows".into(),
        );
        let options: ICoreWebView2EnvironmentOptions = options.into();
        let data = data.clone();
        let (tx, rx) = channel();
        CreateCoreWebView2EnvironmentCompletedHandler::wait_for_async_operation(
            Box::new(move |handler| {
                CreateCoreWebView2EnvironmentWithOptions(None, &data, &options, &handler)
                    .map_err(webview2_com::Error::WindowsError)
            }),
            Box::new(move |code, env| {
                code?;
                let _ = tx.send(env);
                Ok(())
            }),
        )?;
        rx.try_recv().ok().flatten().ok_or_else(|| webview2_com::Error::WindowsError(E_POINTER.into()))
    }

    unsafe fn controller(env: &ICoreWebView2Environment, hwnd: HWND) -> Result<ICoreWebView2Controller, webview2_com::Error> {
        let env = env.clone();
        let (tx, rx) = channel();
        CreateCoreWebView2ControllerCompletedHandler::wait_for_async_operation(
            Box::new(move |handler| {
                env.CreateCoreWebView2Controller(hwnd, &handler).map_err(webview2_com::Error::WindowsError)
            }),
            Box::new(move |code, c| {
                code?;
                let _ = tx.send(c);
                Ok(())
            }),
        )?;
        rx.try_recv().ok().flatten().ok_or_else(|| webview2_com::Error::WindowsError(E_POINTER.into()))
    }

    /// engine フォルダの直下で、いちばん新しいファイルの更新時刻（秒）
    fn version(dir: &std::path::Path) -> u64 {
        let files = std::fs::read_dir(dir).into_iter().flatten().flatten();
        files
            .filter_map(|f| f.metadata().ok()?.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|t| t.as_secs())
            .max()
            .unwrap_or(0)
    }

    unsafe fn prepare(
        controller: &ICoreWebView2Controller,
        dir: &std::path::Path,
        on_message: impl Fn(String) + 'static,
        ready: Rc<Cell<bool>>,
        failed: Rc<Cell<bool>>,
    ) -> windows::core::Result<ICoreWebView2> {
        controller.SetBounds(RECT { left: 0, top: 0, right: 800, bottom: 600 })?;
        controller.SetIsVisible(true)?;
        let view = controller.CoreWebView2()?;
        let mut token = 0;
        view.add_WebMessageReceived(
            &WebMessageReceivedEventHandler::create(Box::new(move |_, args| {
                if let Some(args) = args {
                    let mut s = PWSTR::null();
                    args.WebMessageAsJson(&mut s)?;
                    let s = take_pwstr(s);
                    if ready.get() {
                        on_message(s);
                    } else {
                        // 最初に届くのは { event: 'ready' }
                        ready.set(true);
                        wake();
                    }
                }
                Ok(())
            })),
            &mut token,
        )?;
        view.add_ProcessFailed(
            &ProcessFailedEventHandler::create(Box::new(move |_, _| {
                failed.set(true);
                wake();
                Ok(())
            })),
            &mut token,
        )?;
        view.cast::<ICoreWebView2_3>()?.SetVirtualHostNameToFolderMapping(
            &HSTRING::from(HOST),
            &HSTRING::from(dir),
            COREWEBVIEW2_HOST_RESOURCE_ACCESS_KIND_DENY_CORS,
        )?;
        // 更新した後に、WebView2 が控えていた古いファイルを使わないよう、版ごとに違うアドレスにする
        view.Navigate(&HSTRING::from(format!("https://{HOST}/engine.html?v={}", version(dir))))?;
        Ok(view)
    }
}

/// 開発用。環境変数 MTL_ENGINE_CMD のプログラムと、1 行 1 件の JSON でやり取りする（tests/engine_bridge.mjs）。
#[cfg(not(windows))]
mod host {
    use std::io::{BufRead, BufReader, Write};
    use std::process::{Command, Stdio};
    use std::sync::mpsc::channel;

    pub fn start(
        on_message: impl Fn(String) + Send + 'static,
        on_fail: impl FnOnce(String) + Send + 'static,
    ) -> super::Send {
        let (tx, rx) = channel::<String>();
        std::thread::spawn(move || {
            let child = std::env::var("MTL_ENGINE_CMD").map_err(|_| "MTL_ENGINE_CMD がありません".to_string()).and_then(|c| {
                Command::new("sh")
                    .args(["-c", &c])
                    .env("MTL_ENGINE_DIR", super::engine_dir())
                    .stdin(Stdio::piped())
                    .stdout(Stdio::piped())
                    .spawn()
                    .map_err(|e| e.to_string())
            });
            let mut child = match child {
                Ok(c) => c,
                Err(e) => return on_fail(e),
            };
            let mut stdin = child.stdin.take().expect("stdin");
            let stdout = child.stdout.take().expect("stdout");
            std::thread::spawn(move || {
                for s in rx {
                    if writeln!(stdin, "{s}").is_err() {
                        break;
                    }
                }
            });
            for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                on_message(line);
            }
            let _ = child.wait();
            on_fail("翻訳エンジンが止まりました".into());
        });
        Box::new(move |s| {
            let _ = tx.send(s);
        })
    }
}
