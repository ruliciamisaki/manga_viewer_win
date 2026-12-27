//! Susie プラグインが返す DIB（BITMAPINFO + ビット列）を RGBA に直す。

use ui_text::{t, tf};

/// (幅, 高さ, RGBA)
pub fn dib_to_rgba(info: &[u8], bits: &[u8]) -> Result<(u32, u32, Vec<u8>), String> {
    let rd32 = |o: usize| -> Result<u32, String> {
        info.get(o..o + 4)
            .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
            .ok_or_else(|| t("BITMAPINFO が短すぎます", "BITMAPINFO is too short").to_string())
    };
    let rd16 = |o: usize| -> Result<u16, String> {
        info.get(o..o + 2)
            .map(|b| u16::from_le_bytes([b[0], b[1]]))
            .ok_or_else(|| t("BITMAPINFO が短すぎます", "BITMAPINFO is too short").to_string())
    };
    let header_size = rd32(0)? as usize;
    if header_size < 40 {
        return Err(tf!("対応していない BITMAPINFO（大きさ {header_size}）", "Unsupported BITMAPINFO (size {header_size})"));
    }
    let width = rd32(4)? as i32;
    let height = rd32(8)? as i32;
    let bpp = rd16(14)? as u32;
    let compression = rd32(16)?;
    let clr_used = rd32(32)? as usize;
    if width <= 0 || height == 0 {
        return Err(tf!("画像サイズが不正です ({width}x{height})", "Invalid image size ({width}x{height})"));
    }
    let (w, h) = (width as u32, height.unsigned_abs());
    let bottom_up = height > 0;

    // パレット
    let palette: Vec<[u8; 3]> = if bpp <= 8 {
        let n = if clr_used == 0 { 1usize << bpp } else { clr_used.min(256) };
        (0..n)
            .map(|i| {
                let o = header_size + i * 4;
                info.get(o..o + 3).map_or([0, 0, 0], |q| [q[2], q[1], q[0]])
            })
            .collect()
    } else {
        Vec::new()
    };

    // 16/32bit のビットフィールド
    let masks = if compression == 3 {
        // BITMAPINFOHEADER の直後（V4/V5 ヘッダでも同じ位置）
        let base = 40;
        Some([rd32(base)?, rd32(base + 4)?, rd32(base + 8)?])
    } else if bpp == 16 {
        Some([0x7C00, 0x03E0, 0x001F])
    } else {
        None
    };
    if compression != 0 && compression != 3 {
        return Err(tf!("圧縮された DIB（{compression}）には対応していません", "Compressed DIBs ({compression}) are not supported"));
    }

    let stride = (w as usize * bpp as usize).div_ceil(32) * 4;
    if bits.len() < stride * h as usize {
        return Err(t("ビット列が足りません", "The bitmap data is too short").into());
    }
    let mut out = vec![0u8; w as usize * h as usize * 4];
    let mut all_alpha_zero = true;
    for y in 0..h as usize {
        let sy = if bottom_up { h as usize - 1 - y } else { y };
        let row = &bits[sy * stride..sy * stride + stride];
        for x in 0..w as usize {
            let px = match bpp {
                1 | 4 | 8 => {
                    let bit = x * bpp as usize;
                    let byte = row[bit / 8];
                    let shift = 8 - bpp as usize - (bit % 8);
                    let idx = (byte >> shift) as usize & ((1 << bpp) - 1);
                    let [r, g, b] = palette.get(idx).copied().unwrap_or([0, 0, 0]);
                    [r, g, b, 255]
                }
                16 => {
                    let v = u16::from_le_bytes([row[x * 2], row[x * 2 + 1]]) as u32;
                    let m = masks.unwrap();
                    [mask_to_8(v, m[0]), mask_to_8(v, m[1]), mask_to_8(v, m[2]), 255]
                }
                24 => [row[x * 3 + 2], row[x * 3 + 1], row[x * 3], 255],
                32 => {
                    let v = u32::from_le_bytes([row[x * 4], row[x * 4 + 1], row[x * 4 + 2], row[x * 4 + 3]]);
                    let (r, g, b) = match masks {
                        Some(m) => (mask_to_8(v, m[0]), mask_to_8(v, m[1]), mask_to_8(v, m[2])),
                        None => (row[x * 4 + 2], row[x * 4 + 1], row[x * 4]),
                    };
                    let a = row[x * 4 + 3];
                    all_alpha_zero &= a == 0;
                    [r, g, b, a]
                }
                other => return Err(tf!("{other} ビット色の DIB には対応していません", "{other}-bit DIBs are not supported")),
            };
            let o = (y * w as usize + x) * 4;
            out[o..o + 4].copy_from_slice(&px);
        }
    }
    // 32bit で α が全部 0 なら、α は使われていないとみなす
    if bpp == 32 && all_alpha_zero {
        out.chunks_exact_mut(4).for_each(|p| p[3] = 255);
    }
    Ok((w, h, out))
}

fn mask_to_8(v: u32, mask: u32) -> u8 {
    if mask == 0 {
        return 0;
    }
    let shift = mask.trailing_zeros();
    let max = mask >> shift;
    (((v & mask) >> shift) * 255 / max) as u8
}

#[cfg(test)]
mod tests {
    use super::*;

    fn header(w: i32, h: i32, bpp: u16, clr: u32) -> Vec<u8> {
        let mut b = Vec::new();
        b.extend_from_slice(&40u32.to_le_bytes());
        b.extend_from_slice(&w.to_le_bytes());
        b.extend_from_slice(&h.to_le_bytes());
        b.extend_from_slice(&1u16.to_le_bytes());
        b.extend_from_slice(&bpp.to_le_bytes());
        b.extend_from_slice(&[0; 16]); // compression..yppm
        b.extend_from_slice(&clr.to_le_bytes());
        b.extend_from_slice(&0u32.to_le_bytes());
        b
    }

    #[test]
    fn bottom_up_24bit() {
        let info = header(1, 2, 24, 0);
        // 下の行が先。各行 4 バイト境界。
        let bits = [0, 0, 255, 0, /* */ 255, 0, 0, 0];
        let (w, h, px) = dib_to_rgba(&info, &bits).unwrap();
        assert_eq!((w, h), (1, 2));
        assert_eq!(&px[0..4], &[0, 0, 255, 255]); // 上の行 = 2 行目に記録された青
        assert_eq!(&px[4..8], &[255, 0, 0, 255]);
    }

    #[test]
    fn paletted_4bit() {
        let mut info = header(2, 1, 4, 2);
        info.extend_from_slice(&[0, 0, 0, 0, 255, 255, 255, 0]);
        let bits = [0x10, 0, 0, 0];
        let (_, _, px) = dib_to_rgba(&info, &bits).unwrap();
        assert_eq!(px, [255, 255, 255, 255, 0, 0, 0, 255]);
    }
}
