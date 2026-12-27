//! HEIC/HEIF・AVIF（heifer）。

use rgv_core::{DecodeError, Decoded, Decoder, RgbaImage, Sniff, Source};
use ui_text::t;

pub struct HeifDecoder;

impl Decoder for HeifDecoder {
    fn id(&self) -> &'static str {
        "heif"
    }

    fn name(&self) -> &'static str {
        t("HEIC/HEIF・AVIF", "HEIC/HEIF, AVIF")
    }

    fn extensions(&self) -> &'static [&'static str] {
        &["heic", "heif", "hif", "avif"]
    }

    fn sniff(&self, head: &[u8]) -> Sniff {
        // ISO BMFF の ftyp ボックスと、その中のブランド
        if head.len() >= 12 && &head[4..8] == b"ftyp" {
            let size = u32::from_be_bytes([head[0], head[1], head[2], head[3]]) as usize;
            let end = size.clamp(12, head.len());
            let brands = &head[8..end];
            const KNOWN: [&[u8; 4]; 9] =
                [b"heic", b"heix", b"heim", b"heis", b"hevc", b"hevx", b"mif1", b"msf1", b"avif"];
            if brands.chunks(4).any(|b| KNOWN.iter().any(|k| b == *k)) {
                return Sniff::Yes;
            }
        }
        Sniff::No
    }

    fn decode(&self, src: &Source<'_>) -> Result<Decoded, DecodeError> {
        let options = heifer::Options::new().with_fallback_to_coded_color(true);
        let img = heifer::decode_srgb_rgba8(src.data, &options)
            .map_err(|e| DecodeError::Corrupt(e.to_string()))?;
        let (w, h) = (img.width, img.height);
        let image = RgbaImage::from_raw(w, h, img.data)
            .ok_or_else(|| DecodeError::Corrupt(t("画素数が合いません", "the pixel count does not match").into()))?;
        Ok(Decoded::new(image))
    }
}
