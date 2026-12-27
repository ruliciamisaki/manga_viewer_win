//! 保存。画像の色数や大きさによって、選べない形式がある（仕様.md「できること」）。

use std::collections::HashMap;
use std::io::{BufWriter, Write};

use image::{ImageEncoder, ImageFormat};
use rgv_core::RgbaImage;
use ui_text::{t, tf};

/// 保存できる形式。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SaveFormat {
    Png,
    Bmp,
    Jpeg,
    Gif,
    Tiff,
    WebP,
    Ico,
    Tga,
    Qoi,
    Ppm,
    Farbfeld,
    OpenExr,
    Avif,
}

impl SaveFormat {
    pub const ALL: [SaveFormat; 13] = [
        Self::Png,
        Self::Bmp,
        Self::Jpeg,
        Self::Gif,
        Self::Tiff,
        Self::WebP,
        Self::Ico,
        Self::Tga,
        Self::Qoi,
        Self::Ppm,
        Self::Farbfeld,
        Self::OpenExr,
        Self::Avif,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Png => "PNG",
            Self::Bmp => "BMP",
            Self::Jpeg => "JPEG",
            Self::Gif => "GIF",
            Self::Tiff => "TIFF",
            Self::WebP => t("WebP（可逆）", "WebP (lossless)"),
            Self::Ico => "ICO",
            Self::Tga => "TGA",
            Self::Qoi => "QOI",
            Self::Ppm => "PPM",
            Self::Farbfeld => "farbfeld",
            Self::OpenExr => "OpenEXR",
            Self::Avif => "AVIF",
        }
    }

    pub fn extension(self) -> &'static str {
        match self {
            Self::Png => "png",
            Self::Bmp => "bmp",
            Self::Jpeg => "jpg",
            Self::Gif => "gif",
            Self::Tiff => "tif",
            Self::WebP => "webp",
            Self::Ico => "ico",
            Self::Tga => "tga",
            Self::Qoi => "qoi",
            Self::Ppm => "ppm",
            Self::Farbfeld => "ff",
            Self::OpenExr => "exr",
            Self::Avif => "avif",
        }
    }

    /// この画像をこの形式で保存できるか。できなければ理由を返す。
    pub fn check(self, stats: &ImageStats) -> Result<(), String> {
        match self {
            Self::Gif if stats.colors > 256 => {
                Err(tf!("GIF は 256 色までです（この画像は 257 色以上）", "GIF holds up to 256 colors (this image has more)"))
            }
            Self::Ico if stats.width > 256 || stats.height > 256 => {
                Err(t("ICO は 256x256 までです", "ICO is limited to 256x256").into())
            }
            _ => Ok(()),
        }
    }
}

/// 保存形式を選ぶための画像の性質。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ImageStats {
    pub width: u32,
    pub height: u32,
    /// 色数（257 以上は 257 として数える）
    pub colors: u32,
    /// 半透明・透明の画素があるか
    pub has_alpha: bool,
}

impl ImageStats {
    pub fn of(img: &RgbaImage) -> Self {
        let mut seen = std::collections::HashSet::new();
        let mut has_alpha = false;
        for px in img.as_raw().chunks_exact(4) {
            has_alpha |= px[3] != 255;
            if seen.len() <= 256 {
                seen.insert([px[0], px[1], px[2], px[3]]);
            }
        }
        Self {
            width: img.width(),
            height: img.height(),
            colors: seen.len().min(257) as u32,
            has_alpha,
        }
    }
}

/// 保存する。
pub fn save(img: &RgbaImage, format: SaveFormat, out: &mut dyn Write) -> Result<(), String> {
    format.check(&ImageStats::of(img))?;
    let (w, h) = (img.width(), img.height());
    let mut out = BufWriter::new(out);
    let err = |e: image::ImageError| e.to_string();
    let rgb = || -> Vec<u8> {
        img.as_raw().chunks_exact(4).flat_map(|p| [p[0], p[1], p[2]]).collect()
    };
    match format {
        SaveFormat::Gif => save_gif(img, &mut out)?,
        SaveFormat::Jpeg => image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 92)
            .write_image(&rgb(), w, h, image::ExtendedColorType::Rgb8)
            .map_err(err)?,
        SaveFormat::Ppm => image::codecs::pnm::PnmEncoder::new(&mut out)
            .with_subtype(image::codecs::pnm::PnmSubtype::Pixmap(
                image::codecs::pnm::SampleEncoding::Binary,
            ))
            .write_image(&rgb(), w, h, image::ExtendedColorType::Rgb8)
            .map_err(err)?,
        SaveFormat::OpenExr | SaveFormat::Tiff => {
            // seek が要る形式は一度メモリに書く
            let mut buf = std::io::Cursor::new(Vec::new());
            let f = if format == SaveFormat::Tiff { ImageFormat::Tiff } else { ImageFormat::OpenExr };
            let rgba = image::RgbaImage::from_raw(w, h, img.as_raw().to_vec()).unwrap();
            if f == ImageFormat::OpenExr {
                image::DynamicImage::ImageRgba8(rgba).into_rgba32f().write_to(&mut buf, f)
            } else {
                rgba.write_to(&mut buf, f)
            }
            .map_err(err)?;
            out.write_all(buf.get_ref()).map_err(|e| e.to_string())?;
        }
        other => {
            let f = match other {
                SaveFormat::Png => ImageFormat::Png,
                SaveFormat::Bmp => ImageFormat::Bmp,
                SaveFormat::WebP => ImageFormat::WebP,
                SaveFormat::Ico => ImageFormat::Ico,
                SaveFormat::Tga => ImageFormat::Tga,
                SaveFormat::Qoi => ImageFormat::Qoi,
                SaveFormat::Farbfeld => ImageFormat::Farbfeld,
                SaveFormat::Avif => ImageFormat::Avif,
                _ => unreachable!(),
            };
            let mut buf = std::io::Cursor::new(Vec::new());
            image::RgbaImage::from_raw(w, h, img.as_raw().to_vec())
                .unwrap()
                .write_to(&mut buf, f)
                .map_err(err)?;
            out.write_all(buf.get_ref()).map_err(|e| e.to_string())?;
        }
    }
    out.flush().map_err(|e| e.to_string())
}

/// 色を減らさずに GIF にする（256 色以下が前提）。透明は 1 色にまとめる。
fn save_gif(img: &RgbaImage, out: &mut dyn Write) -> Result<(), String> {
    let mut index: HashMap<[u8; 4], u8> = HashMap::new();
    let mut palette: Vec<u8> = Vec::new();
    let mut transparent = None;
    let mut pixels = Vec::with_capacity((img.width() * img.height()) as usize);
    for px in img.as_raw().chunks_exact(4) {
        let key = if px[3] == 0 { [0, 0, 0, 0] } else { [px[0], px[1], px[2], 255] };
        let n = index.len();
        let i = *index.entry(key).or_insert_with(|| {
            palette.extend_from_slice(&key[..3]);
            if key[3] == 0 {
                transparent = Some(n as u8);
            }
            n as u8
        });
        pixels.push(i);
    }
    let w = u16::try_from(img.width()).map_err(|_| t("GIF には大きすぎます", "The image is too large for GIF"))?;
    let h = u16::try_from(img.height()).map_err(|_| t("GIF には大きすぎます", "The image is too large for GIF"))?;
    // パレットは 2 のべき乗の大きさに
    while palette.len() / 3 < 2 || !(palette.len() / 3).is_power_of_two() {
        palette.extend_from_slice(&[0, 0, 0]);
    }
    let mut enc = gif::Encoder::new(out, w, h, &palette).map_err(|e| e.to_string())?;
    let mut frame = gif::Frame::default();
    frame.width = w;
    frame.height = h;
    frame.buffer = std::borrow::Cow::Owned(pixels);
    frame.transparent = transparent;
    enc.write_frame(&frame).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gif_rejects_full_color() {
        let mut img = RgbaImage::new(300, 1);
        for x in 0..300 {
            img.put(x, 0, [x as u8, (x >> 8) as u8, 0, 255]);
        }
        let s = ImageStats::of(&img);
        assert_eq!(s.colors, 257);
        assert!(SaveFormat::Gif.check(&s).is_err());
        assert!(SaveFormat::Png.check(&s).is_ok());
    }

    #[test]
    fn gif_keeps_exact_colors() {
        let mut img = RgbaImage::new(3, 1);
        img.put(0, 0, [1, 2, 3, 255]);
        img.put(1, 0, [250, 251, 252, 255]);
        img.put(2, 0, [0, 0, 0, 0]);
        let mut buf = Vec::new();
        save(&img, SaveFormat::Gif, &mut buf).unwrap();
        let back = image::load_from_memory_with_format(&buf, ImageFormat::Gif).unwrap().into_rgba8();
        assert_eq!(back.get_pixel(0, 0).0, [1, 2, 3, 255]);
        assert_eq!(back.get_pixel(1, 0).0, [250, 251, 252, 255]);
        assert_eq!(back.get_pixel(2, 0).0[3], 0);
    }

    #[test]
    fn png_round_trip() {
        let mut img = RgbaImage::new(2, 2);
        img.put(1, 1, [10, 20, 30, 128]);
        let mut buf = Vec::new();
        save(&img, SaveFormat::Png, &mut buf).unwrap();
        let back = image::load_from_memory(&buf).unwrap().into_rgba8();
        assert_eq!(back.get_pixel(1, 1).0, [10, 20, 30, 128]);
    }
}
