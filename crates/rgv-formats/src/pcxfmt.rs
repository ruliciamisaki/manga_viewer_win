//! PCX（ZSoft Paintbrush）。

use rgv_core::{DecodeError, Decoded, Decoder, RgbaImage, Sniff, Source};

pub struct PcxDecoder;

impl Decoder for PcxDecoder {
    fn id(&self) -> &'static str {
        "pcx"
    }

    fn name(&self) -> &'static str {
        "PCX"
    }

    fn extensions(&self) -> &'static [&'static str] {
        &["pcx"]
    }

    fn sniff(&self, head: &[u8]) -> Sniff {
        // 製造者 $0A、版 0/2/3/4/5、符号化 0/1
        match head {
            [0x0A, 0 | 2 | 3 | 4 | 5, 0 | 1, ..] => Sniff::Yes,
            _ => Sniff::No,
        }
    }

    fn decode(&self, src: &Source<'_>) -> Result<Decoded, DecodeError> {
        let err = |e: std::io::Error| DecodeError::Corrupt(e.to_string());
        let mut r = pcx::Reader::from_mem(src.data).map_err(err)?;
        let (w, h) = (r.width() as u32, r.height() as u32);
        let mut img = RgbaImage::new(w, h);
        if r.is_paletted() {
            let mut rows = vec![0u8; w as usize * h as usize];
            for row in rows.chunks_mut(w as usize) {
                r.next_row_paletted(row).map_err(err)?;
            }
            let mut pal = [0u8; 256 * 3];
            r.read_palette(&mut pal).map_err(err)?;
            for (i, &c) in rows.iter().enumerate() {
                let p = c as usize * 3;
                img.put(i as u32 % w, i as u32 / w, [pal[p], pal[p + 1], pal[p + 2], 255]);
            }
        } else {
            let mut row = vec![0u8; w as usize * 3];
            for y in 0..h {
                r.next_row_rgb(&mut row).map_err(err)?;
                for x in 0..w {
                    let p = x as usize * 3;
                    img.put(x, y, [row[p], row[p + 1], row[p + 2], 255]);
                }
            }
        }
        Ok(Decoded::new(img))
    }
}
