//! ウィンドウとタスクバーのアイコン。
//! eframe に任せると 1 枚の絵を縮めて使い、小さいときにつぶれるので、
//! 実行ファイルに入れた大きさ別の絵から、画面の拡大率に合うものを自分で選ぶ。

#[cfg(windows)]
pub fn apply(cc: &eframe::CreationContext<'_>) {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::UI::HiDpi::{GetDpiForWindow, GetSystemMetricsForDpi};
    use windows::Win32::UI::WindowsAndMessaging::*;
    use windows::core::PCWSTR;

    let Ok(handle) = cc.window_handle() else { return };
    let RawWindowHandle::Win32(handle) = handle.as_raw() else { return };
    let window = HWND(handle.hwnd.get() as *mut _);
    // winresource が付けるアイコンの番号
    let id = PCWSTR(1 as *const u16);

    // SAFETY: window は eframe が作ったばかりの、このスレッドのウィンドウ。
    // アイコンは終了まで使うので解放しない。
    unsafe {
        let Ok(module) = GetModuleHandleW(None) else { return };
        let dpi = GetDpiForWindow(window);
        for (kind, metric) in [(ICON_BIG, SM_CXICON), (ICON_SMALL, SM_CXSMICON)] {
            let size = GetSystemMetricsForDpi(metric, dpi);
            if let Ok(icon) = LoadImageW(Some(module.into()), id, IMAGE_ICON, size, size, LR_DEFAULTCOLOR) {
                SendMessageW(window, WM_SETICON, Some(WPARAM(kind as usize)), Some(LPARAM(icon.0 as isize)));
            }
        }
    }
}

#[cfg(not(windows))]
pub fn apply(_: &eframe::CreationContext<'_>) {}
