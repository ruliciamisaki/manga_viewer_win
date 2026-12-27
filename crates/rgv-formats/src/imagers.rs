//! image crate で読む形式。

use std::io::Cursor;

use image::{ImageFormat, ImageReader};
use rgv_core::{DecodeError, Decoded, Decoder, RgbaImage, Sniff, Source};
use ui_text::t;

struct ImageRsDecoder {
    format: ImageFormat,
    id: &'static str,
    name: &'static str,
    extensions: &'static [&'static str],
}

/// 扱う形式の一覧。
pub fn decoders() -> Vec<Box<dyn Decoder>> {
    use ImageFormat as F;
    let list: [(F, &str, &str, &[&str]); 14] = [
        (F::Bmp, "bmp", "BMP", &["bmp", "dib", "rle"]),
        (F::Gif, "gif", "GIF", &["gif"]),
        (F::Jpeg, "jpeg", "JPEG", &["jpg", "jpeg", "jfif", "jpe"]),
        (F::Png, "png", "PNG", &["png"]),
        (F::Tiff, "tiff", "TIFF", &["tif", "tiff"]),
        (F::WebP, "webp", "WebP", &["webp"]),
        (F::Ico, "ico", "ICO", &["ico"]),
        (F::Tga, "tga", "TGA", &["tga"]),
        (F::Dds, "dds", "DDS", &["dds"]),
        (F::Qoi, "qoi", "QOI", &["qoi"]),
        (F::Pnm, "pnm", "PNM (PBM/PGM/PPM)", &["pnm", "pbm", "pgm", "ppm", "pam"]),
        (F::Farbfeld, "farbfeld", "farbfeld", &["ff"]),
        (F::OpenExr, "exr", "OpenEXR", &["exr"]),
        (F::Hdr, "hdr", "Radiance HDR", &["hdr"]),
    ];
    list.into_iter()
        .map(|(format, id, name, extensions)| {
            Box::new(ImageRsDecoder { format, id, name, extensions }) as Box<dyn Decoder>
        })
        .collect()
}

impl Decoder for ImageRsDecoder {
    fn id(&self) -> &'static str {
        self.id
    }

    fn name(&self) -> &'static str {
        self.name
    }

    fn extensions(&self) -> &'static [&'static str] {
        self.extensions
    }

    fn sniff(&self, head: &[u8]) -> Sniff {
        match self.format {
            // TGA は先頭に署名が無い
            ImageFormat::Tga => Sniff::Unknown,
            f => match image::guess_format(head) {
                Ok(g) if g == f => Sniff::Yes,
                _ => Sniff::No,
            },
        }
    }

    fn decode(&self, src: &Source<'_>) -> Result<Decoded, DecodeError> {
        let mut reader = ImageReader::with_format(Cursor::new(src.data), self.format);
        reader.no_limits();
        let img = reader
            .decode()
            .map_err(|e| match e {
                image::ImageError::Unsupported(u) => DecodeError::Unsupported(u.to_string()),
                other => DecodeError::Corrupt(other.to_string()),
            })?
            .into_rgba8();
        let (w, h) = img.dimensions();
        let image = RgbaImage::from_raw(w, h, img.into_raw())
            .ok_or_else(|| DecodeError::Corrupt(t("画素数が合いません", "the pixel count does not match").into()))?;
        Ok(Decoded::new(image))
    }
}
