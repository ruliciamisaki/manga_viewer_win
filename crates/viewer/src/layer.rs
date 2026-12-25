//! 画像 1 枚ぶんのテクスチャ。縮小表示のときは、その大きさに合わせてなめらかに縮めたものを使う
//! （GPU の単純な縮小だと、漫画の網点にモアレが出て文字も痩せるため）。

use std::sync::Arc;

use eframe::egui::{self, ColorImage, TextureHandle, TextureOptions};
use fast_image_resize as fir;
use rgv_core::RgbaImage;

pub struct Layer {
    image: Arc<RgbaImage>,
    name: String,
    full: Option<TextureHandle>,
    fitted: Option<([u32; 2], TextureHandle)>,
    last_size: [u32; 2],
    magnify: egui::TextureFilter,
}

impl Layer {
    pub fn new(name: String, image: Arc<RgbaImage>) -> Self {
        Self { image, name, full: None, fitted: None, last_size: [0, 0], magnify: egui::TextureFilter::Nearest }
    }

    /// 拡大するときもなめらかにする（訳文用。画像は角を立てたまま）。
    pub fn smooth(mut self) -> Self {
        self.magnify = egui::TextureFilter::Linear;
        self
    }

    /// 最後に表示した幅（物理ピクセル）。
    pub fn shown_width(&self) -> Option<u32> {
        (self.last_size[0] > 0).then_some(self.last_size[0])
    }

    /// 画面上で `size`（物理ピクセル）に表示するときのテクスチャ。
    pub fn texture(&mut self, ctx: &egui::Context, size: [u32; 2]) -> egui::TextureId {
        let (w, h) = (self.image.width(), self.image.height());
        let settled = self.fitted.is_none() || self.last_size == size;
        self.last_size = size;
        if size[0] < w && size[1] < h && size[0] > 0 && size[1] > 0 {
            if let Some((s, t)) = &self.fitted {
                if *s == size {
                    return t.id();
                }
            }
            // ウインドウの大きさを変えている最中は、止まるまで作り直さない
            if settled {
                if let Some(px) = resize(&self.image, size) {
                    let t = load(ctx, &self.name, size, &px, TextureOptions::LINEAR);
                    let id = t.id();
                    self.fitted = Some((size, t));
                    return id;
                }
            } else {
                ctx.request_repaint();
                if let Some((_, t)) = &self.fitted {
                    return t.id();
                }
            }
        }
        if self.full.is_none() {
            // 画像の拡大は角を立てたまま（昔の画像のドットを潰さない）
            let opt = TextureOptions {
                magnification: self.magnify,
                minification: egui::TextureFilter::Linear,
                ..Default::default()
            };
            let max = ctx.input(|i| i.max_texture_side).max(1024) as u32;
            let long = w.max(h);
            let t = if long > max {
                let f = |v: u32| ((v as u64 * max as u64 / long as u64) as u32).max(1);
                let s = [f(w), f(h)];
                resize(&self.image, s).map(|px| load(ctx, &self.name, s, &px, opt))
            } else {
                Some(load(ctx, &self.name, [w, h], self.image.as_raw(), opt))
            };
            self.full = t;
        }
        self.full.as_ref().map_or(egui::TextureId::default(), |t| t.id())
    }
}

fn load(ctx: &egui::Context, name: &str, size: [u32; 2], px: &[u8], opt: TextureOptions) -> TextureHandle {
    ctx.load_texture(name, ColorImage::from_rgba_unmultiplied(size.map(|v| v as usize), px), opt)
}

pub fn resize(img: &RgbaImage, size: [u32; 2]) -> Option<Vec<u8>> {
    let src = fir::images::ImageRef::new(img.width(), img.height(), img.as_raw(), fir::PixelType::U8x4).ok()?;
    let mut dst = fir::images::Image::new(size[0], size[1], fir::PixelType::U8x4);
    fir::Resizer::new().resize(&src, &mut dst, None).ok()?;
    Some(dst.into_vec())
}
