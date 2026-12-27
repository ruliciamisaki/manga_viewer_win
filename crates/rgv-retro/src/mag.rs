//! MAG（まきちゃんNET の MAKI02 形式）。
//!
//! 資料: docs/formats/MAGBIBLE.DOC、正誤表01.DOC。
//! - 先頭は "MAKI02  " + 機種(4) + ユーザー名(18) + メモ … $1A。その後 $00 から 32 バイトのヘッダ。
//! - ヘッダ内のオフセットはヘッダ先頭から。数値はリトルエンディアン。
//! - 1 ピクセル = 2 バイト（16 色なら横 4 ドット、256 色なら横 2 ドット）。
//! - フラグ(4bit)は周囲のどのピクセルと同じかを表し、フラグA(1bit)/フラグB(1byte)で
//!   1 ライン上のフラグとの排他的差分として記録される。

use rgv_core::{DecodeError, Decoded, Decoder, PixelAspect, RgbaImage, Sniff, Source};

use crate::common::{byte, check_size, le16, le32};
use ui_text::t;

const SIGNATURE: &[u8] = b"MAKI02  ";

/// フラグ番号ごとの参照位置（左へ何ピクセル, 上へ何ライン）。MAGBIBLE.DOC 3 ページの図より。
const FLAG_OFFSETS: [(usize, usize); 16] = [
    (0, 0),
    (1, 0),
    (2, 0),
    (4, 0),
    (0, 1),
    (1, 1),
    (0, 2),
    (1, 2),
    (2, 2),
    (0, 4),
    (1, 4),
    (2, 4),
    (0, 8),
    (1, 8),
    (2, 8),
    (0, 16),
];

pub struct MagDecoder;

impl Decoder for MagDecoder {
    fn id(&self) -> &'static str {
        "mag"
    }

    fn name(&self) -> &'static str {
        "MAG (MAKI02)"
    }

    fn extensions(&self) -> &'static [&'static str] {
        &["mag", "mki"]
    }

    fn sniff(&self, head: &[u8]) -> Sniff {
        if head.starts_with(SIGNATURE) {
            Sniff::Yes
        } else {
            Sniff::No
        }
    }

    fn decode(&self, src: &Source<'_>) -> Result<Decoded, DecodeError> {
        decode(src.data)
    }
}

fn decode(d: &[u8]) -> Result<Decoded, DecodeError> {
    if !d.starts_with(SIGNATURE) {
        return Err(DecodeError::NotThisFormat);
    }
    // コメント領域: $1A まで。ヘッダはその後の最初の $00 から。
    let eof = d
        .iter()
        .position(|&b| b == 0x1A)
        .ok_or_else(|| DecodeError::Corrupt(t("コメントの終わり($1A)がありません", "the end of the comment ($1A) is missing").into()))?;
    let h = d[eof..]
        .iter()
        .position(|&b| b == 0)
        .map(|i| eof + i)
        .ok_or_else(|| DecodeError::Corrupt(t("ヘッダが見つかりません", "the header was not found").into()))?;
    let comment = d[SIGNATURE.len()..eof].to_vec();

    let mode = byte(d, h + 3)?;
    let start_x = le16(d, h + 4)? as u32;
    let start_y = le16(d, h + 6)? as u32;
    let end_x = le16(d, h + 8)? as u32;
    let end_y = le16(d, h + 10)? as u32;
    let flag_a = h + le32(d, h + 12)? as usize;
    let flag_b = h + le32(d, h + 16)? as usize;
    let pixel = h + le32(d, h + 24)? as usize;

    if end_x < start_x || end_y < start_y {
        return Err(DecodeError::Corrupt(t("表示範囲が不正です", "the display area is invalid").into()));
    }

    let colors: usize = if mode & 0x80 != 0 { 256 } else { 16 };
    let dots_per_pixel: u32 = if colors == 256 { 2 } else { 4 };
    // フラグ 1 バイト = 2 ピクセル分。横はこの単位で記録されている。
    let align = dots_per_pixel * 2;
    let aligned_x = start_x / align * align;
    let stored_w = (end_x / align - start_x / align + 1) * align;
    let height = end_y - start_y + 1;
    let width = end_x - start_x + 1;
    check_size(stored_w, height)?;

    // パレット: ヘッダ(32)の直後、GRB 各 1 バイト。
    let pal_off = h + 32;
    let pal_bytes = d
        .get(pal_off..pal_off + colors * 3)
        .ok_or_else(|| DecodeError::Corrupt(t("パレットが途中で切れています", "the palette is cut off").into()))?;
    let palette: Vec<[u8; 3]> = pal_bytes.chunks_exact(3).map(|c| [c[1], c[0], c[2]]).collect();

    let px_per_line = (stored_w / dots_per_pixel) as usize;
    let flag_bytes = px_per_line / 2;
    let height_us = height as usize;

    let mut warnings = Vec::new();
    let mut short = false;
    let rd = |pos: &mut usize, short: &mut bool| -> u8 {
        let v = d.get(*pos).copied();
        *pos += 1;
        v.unwrap_or_else(|| {
            *short = true;
            0
        })
    };

    // vram: 1 ピクセル 2 バイト
    let mut vram = vec![0u8; px_per_line * height_us * 2];
    let mut flags = vec![0u8; flag_bytes];
    let mut a_pos = flag_a;
    let mut a_bit = 8u32;
    let mut a_byte = 0u8;
    let mut b_pos = flag_b;
    let mut p_pos = pixel;

    for y in 0..height_us {
        // フラグの展開（1 ライン上との排他的差分）
        for f in flags.iter_mut() {
            if a_bit == 8 {
                a_byte = rd(&mut a_pos, &mut short);
                a_bit = 0;
            }
            let set = (a_byte << a_bit) & 0x80 != 0;
            a_bit += 1;
            if set {
                *f ^= rd(&mut b_pos, &mut short);
            }
        }
        // ピクセルの展開
        for (i, &f) in flags.iter().enumerate() {
            for (half, flag) in [(0, f >> 4), (1, f & 0x0F)] {
                let x = i * 2 + half;
                let dst = (y * px_per_line + x) * 2;
                if flag == 0 {
                    vram[dst] = rd(&mut p_pos, &mut short);
                    vram[dst + 1] = rd(&mut p_pos, &mut short);
                } else {
                    let (dx, dy) = FLAG_OFFSETS[flag as usize];
                    if x >= dx && y >= dy {
                        let src = ((y - dy) * px_per_line + (x - dx)) * 2;
                        vram[dst] = vram[src];
                        vram[dst + 1] = vram[src + 1];
                    } else {
                        short = true; // 範囲外参照（壊れたデータ）
                    }
                }
            }
        }
    }
    if short {
        warnings.push(t("データが足りないか、範囲外を参照しています", "The data is too short or points outside the image").to_string());
    }

    // 色番号へ（16 色は 1 バイトに 2 ドット、上位が左）
    let mut indices = Vec::with_capacity(width as usize * height_us);
    let x_skip = (start_x - aligned_x) as usize;
    for y in 0..height_us {
        let line = &vram[y * px_per_line * 2..(y + 1) * px_per_line * 2];
        let dots: Box<dyn Iterator<Item = u16>> = if colors == 16 {
            Box::new(line.iter().flat_map(|&b| [(b >> 4) as u16, (b & 0x0F) as u16]))
        } else {
            Box::new(line.iter().map(|&b| b as u16))
        };
        indices.extend(dots.skip(x_skip).take(width as usize));
    }

    let mut out = Decoded::new(RgbaImage::from_indexed(width, height, &indices, &palette));
    if mode & 0x01 != 0 {
        // 200 ラインフラグ: ドットの縦横比が 2:1 の縦長
        out.aspect = PixelAspect::new(1, 2);
    }
    let comment = trim_comment(&comment);
    out.comment = (!comment.is_empty()).then_some(comment);
    out.warnings = warnings;
    Ok(out)
}

/// コメント領域は 機種(4) + ユーザー名(18) + メモ。表示用に末尾の空白を落とす。
fn trim_comment(c: &[u8]) -> Vec<u8> {
    let end = c.iter().rposition(|&b| b != b' ' && b != 0).map_or(0, |i| i + 1);
    c[..end].to_vec()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 16 色・8x2 ドットの MAG を手で組み立てる。
    /// 1 ライン目: 4 ドットの塊 2 つ（色 1,2,3,4 / 5,6,7,8）を生で記録。
    /// 2 ライン目: フラグ 4（真上と同じ）×2 で全部コピー。
    fn sample(mode: u8) -> Vec<u8> {
        let mut f = Vec::new();
        f.extend_from_slice(b"MAKI02  TEST");
        f.extend_from_slice(&[b' '; 18]);
        f.push(0x1A);
        let h = f.len();
        let mut hd = [0u8; 32];
        hd[3] = mode;
        hd[8..10].copy_from_slice(&7u16.to_le_bytes()); // end x
        hd[10..12].copy_from_slice(&1u16.to_le_bytes()); // end y
        let pal = 16 * 3;
        let flag_a = 32 + pal as u32;
        // フラグA: 1 ライン 1 バイト分のフラグ(2 ピクセル)×2 ライン = 2 ビット → 1 バイト
        // 1 ライン目: ビット 0（フラグ 0,0 のまま）、2 ライン目: ビット 1（$44 と XOR）
        let flag_b = flag_a + 2;
        let pixel = flag_b + 2;
        hd[12..16].copy_from_slice(&flag_a.to_le_bytes());
        hd[16..20].copy_from_slice(&flag_b.to_le_bytes());
        hd[20..24].copy_from_slice(&2u32.to_le_bytes());
        hd[24..28].copy_from_slice(&pixel.to_le_bytes());
        hd[28..32].copy_from_slice(&4u32.to_le_bytes());
        f.extend_from_slice(&hd);
        for i in 0..16u8 {
            // GRB
            f.extend_from_slice(&[i * 16, i * 16 + 1, i * 16 + 2]);
        }
        assert_eq!(f.len() - h, flag_a as usize);
        f.extend_from_slice(&[0b0100_0000, 0]); // フラグA
        f.extend_from_slice(&[0x44, 0]); // フラグB
        f.extend_from_slice(&[0x12, 0x34, 0x56, 0x78]); // ピクセル
        f
    }

    #[test]
    fn decodes_sample() {
        let out = decode(&sample(0)).unwrap();
        let img = &out.image;
        assert_eq!((img.width(), img.height()), (8, 2));
        for y in 0..2 {
            for x in 0..8u32 {
                let c = (x + 1) as u8;
                // パレット i は G=i*16, R=i*16+1, B=i*16+2
                assert_eq!(img.get(x, y), [c * 16 + 1, c * 16, c * 16 + 2, 255], "({x},{y})");
            }
        }
        assert!(out.warnings.is_empty());
        assert_eq!(out.aspect, PixelAspect::SQUARE);
        assert_eq!(out.comment.as_deref(), Some(&b"TEST"[..]));
    }

    #[test]
    fn line200_flag_gives_tall_dots() {
        let out = decode(&sample(1)).unwrap();
        assert_eq!(out.aspect, PixelAspect::new(1, 2));
    }
}
