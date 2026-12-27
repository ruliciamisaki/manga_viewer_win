//! Susie プラグインの補助プログラム。
//!
//! 本体（64bit）から起動され、標準入出力で依頼を受ける。
//! 32bit 版（.spi 用）と 64bit 版（.sph 用）を同じソースから作る。
//! プラグインが落ちても本体を巻き込まないよう、別プロセスにしてある。

#[cfg(windows)]
fn main() {
    ui_text::set_english(std::env::var(rgv_susie::LANG_ENV).is_ok_and(|v| v == "en"));
    win::run();
}

#[cfg(not(windows))]
fn main() {
    eprintln!("Susie プラグインは Windows でのみ使えます");
    std::process::exit(1);
}

#[cfg(windows)]
mod win {
    use std::collections::HashMap;
    use std::ffi::c_void;
    use std::io::{self, BufReader, BufWriter, Write};
    use std::os::windows::ffi::OsStrExt;

    use rgv_susie::dib::dib_to_rgba;
    use rgv_susie::proto::*;
    use ui_text::{t, tf};

    type Handle = *mut c_void;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn LoadLibraryW(name: *const u16) -> Handle;
        fn GetProcAddress(module: Handle, name: *const u8) -> *const c_void;
        fn LocalLock(mem: Handle) -> *mut c_void;
        fn LocalUnlock(mem: Handle) -> i32;
        fn LocalFree(mem: Handle) -> Handle;
        fn LocalSize(mem: Handle) -> usize;
        fn SetErrorMode(mode: u32) -> u32;
    }

    // Susie Plug-in API（00IN）。32bit では stdcall、64bit では Windows の標準の呼び出し規約。
    type GetPluginInfoFn = unsafe extern "system" fn(i32, *mut u8, i32) -> i32;
    type IsSupportedFn = unsafe extern "system" fn(*const u8, usize) -> i32;
    type ProgressFn = unsafe extern "system" fn(i32, i32, isize) -> i32;
    type GetPictureFn =
        unsafe extern "system" fn(*const u8, isize, u32, *mut Handle, *mut Handle, ProgressFn, isize) -> i32;

    unsafe extern "system" fn progress(_n: i32, _d: i32, _l: isize) -> i32 {
        0 // 0 = 続ける
    }

    struct Plugin {
        get_info: GetPluginInfoFn,
        is_supported: Option<IsSupportedFn>,
        get_picture: Option<GetPictureFn>,
    }

    fn load(path: &str) -> Result<Plugin, String> {
        let wide: Vec<u16> = std::ffi::OsStr::new(path).encode_wide().chain([0]).collect();
        // SAFETY: Win32 API の呼び出し。戻り値は null を確かめてから使う。
        unsafe {
            let m = LoadLibraryW(wide.as_ptr());
            if m.is_null() {
                return Err(tf!("読み込めません: {}", "Could not load it: {}", io::Error::last_os_error()));
            }
            let get = |name: &[u8]| GetProcAddress(m, name.as_ptr());
            let gi = get(b"GetPluginInfo\0");
            if gi.is_null() {
                return Err(t("GetPluginInfo がありません（Susie プラグインではない）", "GetPluginInfo is missing (not a Susie plug-in)").into());
            }
            let is = get(b"IsSupported\0");
            let gp = get(b"GetPicture\0");
            Ok(Plugin {
                get_info: std::mem::transmute::<*const c_void, GetPluginInfoFn>(gi),
                is_supported: (!is.is_null()).then(|| std::mem::transmute::<*const c_void, IsSupportedFn>(is)),
                get_picture: (!gp.is_null()).then(|| std::mem::transmute::<*const c_void, GetPictureFn>(gp)),
            })
        }
    }

    fn sjis(s: &str) -> Vec<u8> {
        let mut v = encoding_rs::SHIFT_JIS.encode(s).0.into_owned();
        v.push(0);
        v
    }

    fn info_string(p: &Plugin, no: i32) -> Option<String> {
        let mut buf = vec![0u8; 1024];
        // SAFETY: 大きさを伝えたバッファに書かせる。
        let n = unsafe { (p.get_info)(no, buf.as_mut_ptr(), buf.len() as i32) };
        if n <= 0 {
            return None;
        }
        let end = buf.iter().position(|&b| b == 0).unwrap_or((n as usize).min(buf.len()));
        Some(encoding_rs::SHIFT_JIS.decode(&buf[..end]).0.into_owned())
    }

    fn plugin_info(p: &Plugin) -> PluginInfo {
        let api = info_string(p, 0).unwrap_or_default();
        let about = info_string(p, 1).unwrap_or_default();
        let mut formats = Vec::new();
        let mut i = 2;
        while let Some(pat) = info_string(p, i) {
            let desc = info_string(p, i + 1).unwrap_or_default();
            formats.push((pat, desc));
            i += 2;
            if i > 512 {
                break;
            }
        }
        PluginInfo { api, about, formats }
    }

    fn decode(p: &Plugin, name: &str, data: &[u8]) -> Result<Option<(u32, u32, Vec<u8>)>, String> {
        let gp = p.get_picture.ok_or(t("GetPicture がありません", "GetPicture is missing"))?;
        if let Some(is) = p.is_supported {
            // 先頭 2KB を渡す（足りなければ 0 で埋める）
            let mut head = vec![0u8; 2048];
            let n = data.len().min(2048);
            head[..n].copy_from_slice(&data[..n]);
            let fname = sjis(name);
            // SAFETY: 2KB のバッファへのポインタを渡す（上位ワードが 0 でないのでバッファと解釈される）
            if unsafe { is(fname.as_ptr(), head.as_ptr() as usize) } == 0 {
                return Ok(None);
            }
        }
        let mut hinfo: Handle = std::ptr::null_mut();
        let mut hbits: Handle = std::ptr::null_mut();
        // SAFETY: flag=1 でメモリ上のデータを渡す。返ったハンドルは LocalFree で解放する。
        unsafe {
            let r = gp(data.as_ptr(), data.len() as isize, 1, &mut hinfo, &mut hbits, progress, 0);
            if r != 0 || hinfo.is_null() || hbits.is_null() {
                free(hinfo);
                free(hbits);
                return Err(tf!("GetPicture が失敗しました（{r}）", "GetPicture failed ({r})"));
            }
            let info = copy_local(hinfo);
            let bits = copy_local(hbits);
            free(hinfo);
            free(hbits);
            dib_to_rgba(&info, &bits).map(Some)
        }
    }

    unsafe fn copy_local(h: Handle) -> Vec<u8> {
        unsafe {
            let size = LocalSize(h);
            let p = LocalLock(h) as *const u8;
            if p.is_null() {
                return Vec::new();
            }
            let v = std::slice::from_raw_parts(p, size).to_vec();
            LocalUnlock(h);
            v
        }
    }

    unsafe fn free(h: Handle) {
        if !h.is_null() {
            unsafe {
                LocalFree(h);
            }
        }
    }

    pub fn run() {
        // プラグインの読み込み失敗でダイアログを出さない
        unsafe {
            SetErrorMode(0x0001 | 0x0002 | 0x8000);
        }
        let mut input = BufReader::new(io::stdin().lock());
        let mut output = BufWriter::new(io::stdout().lock());
        let mut plugins: HashMap<String, Result<Plugin, String>> = HashMap::new();
        loop {
            let Ok(cmd) = read_u8(&mut input) else { return };
            let result: io::Result<()> = (|| {
                match cmd {
                    CMD_LIST => {
                        let path = read_str(&mut input)?;
                        let p = plugins.entry(path.clone()).or_insert_with(|| load(&path));
                        match p {
                            Ok(p) => {
                                write_u8(&mut output, OK)?;
                                write_info(&mut output, &plugin_info(p))?;
                            }
                            Err(e) => {
                                write_u8(&mut output, ERR)?;
                                write_str(&mut output, e)?;
                            }
                        }
                    }
                    CMD_DECODE => {
                        let path = read_str(&mut input)?;
                        let name = read_str(&mut input)?;
                        let data = read_bytes(&mut input)?;
                        let p = plugins.entry(path.clone()).or_insert_with(|| load(&path));
                        let r = match p {
                            Ok(p) => decode(p, &name, &data),
                            Err(e) => Err(e.clone()),
                        };
                        match r {
                            Ok(Some((w, h, rgba))) => {
                                write_u8(&mut output, OK)?;
                                write_u32(&mut output, w)?;
                                write_u32(&mut output, h)?;
                                write_bytes(&mut output, &rgba)?;
                            }
                            Ok(None) => write_u8(&mut output, NOT_SUPPORTED)?,
                            Err(e) => {
                                write_u8(&mut output, ERR)?;
                                write_str(&mut output, &e)?;
                            }
                        }
                    }
                    _ => std::process::exit(0),
                }
                output.flush()
            })();
            if result.is_err() {
                return;
            }
        }
    }
}
