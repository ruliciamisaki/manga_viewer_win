//! PDF のページを画像にする（同梱の pdfium を使う）。

use std::path::Path;
use std::sync::OnceLock;

use pdfium_render::prelude::*;
use rgv_core::RgbaImage;

/// 画像にするときの長い方の辺（ピクセル）。OCR と拡大表示の両方に足りる大きさ。
pub const LONG_SIDE: f32 = 2400.0;

fn pdfium() -> Result<&'static Pdfium, String> {
    static LIB: OnceLock<Result<Pdfium, String>> = OnceLock::new();
    LIB.get_or_init(|| {
        let path = Pdfium::pdfium_platform_library_name_at_path(&crate::exe_dir());
        Pdfium::bind_to_library(&path)
            .map(Pdfium::new)
            .map_err(|e| format!("PDF を開くための部品（{}）を読み込めません: {e}", path.display()))
    })
    .as_ref()
    .map_err(Clone::clone)
}

fn open(path: &Path) -> Result<PdfDocument<'static>, String> {
    pdfium()?.load_pdf_from_file(path, None).map_err(|e| match e {
        PdfiumError::PdfiumLibraryInternalError(PdfiumInternalError::PasswordError) => {
            "パスワード付きの PDF は開けません".into()
        }
        e => format!("PDF を開けません: {e}"),
    })
}

pub fn page_count(path: &Path) -> Result<usize, String> {
    Ok(open(path)?.pages().len() as usize)
}

pub fn render(path: &Path, page: usize, long_side: f32) -> Result<RgbaImage, String> {
    let doc = open(path)?;
    let page = doc.pages().get(page as _).map_err(|e| format!("ページを読めません: {e}"))?;
    let factor = long_side / page.width().value.max(page.height().value).max(1.0);
    let bmp = page
        .render_with_config(&PdfRenderConfig::new().scale_page_by_factor(factor))
        .map_err(|e| format!("ページを画像にできません: {e}"))?;
    RgbaImage::from_raw(bmp.width() as u32, bmp.height() as u32, bmp.as_rgba_bytes())
        .ok_or_else(|| "ページの画素数が合いません".into())
}
