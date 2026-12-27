//! Pi（やなぎさわ氏の 16/256 色形式）。
//!
//! 資料: docs/formats/PITECH.TXT（2nd Edition, '91-3-24）。
//! Pi の作者やなぎさわ氏の希望により、アプリのどこかに原作者として氏の名を記すこと。
//!
//! 概要:
//! - 'P' 'i' + コメント … $1A、0 以外のダミー … $00、モード、比率 n,m、プレーン数、
//!   機種(4)、予約エリアのサイズ(2)と中身、幅(2)、高さ(2)、パレット。数値はビッグエンディアン。
//! - 画素は横 2 ドット単位。左上の 2 ドットの色を記録し、それが画像の上 2 ラインを
//!   満たしていると仮定する。以後「位置＋長さ」で周囲からのコピー、前回と同じ位置なら
//!   色を直接記録する（続きフラグが 1 の間繰り返す）。
//! - 色は「1 ドット左の色」ごとの 16 通り（256 色なら 256 通り）の MRU 表の何番目かで記録。

use rgv_core::{BitReader, DecodeError, Decoded, Decoder, PixelAspect, RgbaImage, Sniff, Source};

use crate::common::{be16, byte, check_size, expand_bits, skip_comment};
use ui_text::{t, tf};

pub struct PiDecoder;

impl Decoder for PiDecoder {
    fn id(&self) -> &'static str {
        "pi"
    }

    fn name(&self) -> &'static str {
        "Pi"
    }

    fn extensions(&self) -> &'static [&'static str] {
        &["pi"]
    }

    fn sniff(&self, head: &[u8]) -> Sniff {
        // "Pi" の 2 文字だけでは弱いので、コメントの終わりがあるかも見る。
        if head.starts_with(b"Pi") && head.iter().take(4096).any(|&b| b == 0x1A) {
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
    if !d.starts_with(b"Pi") {
        return Err(DecodeError::NotThisFormat);
    }
    let (comment, mut p) = skip_comment(d, 2)?;
    let mode = byte(d, p)?;
    let ratio_n = byte(d, p + 1)? as u32;
    let ratio_m = byte(d, p + 2)? as u32;
    let planes = byte(d, p + 3)?;
    // p+4..p+8 は機種名
    let reserved = be16(d, p + 8)? as usize;
    p += 10 + reserved;
    let width = be16(d, p)? as u32;
    let height = be16(d, p + 2)? as u32;
    p += 4;
    check_size(width, height)?;

    let color_bits: u32 = match planes {
        4 => 4,
        8 => 8,
        // 8 色は 16 色で対応する、とある。念のため 1〜3 プレーンも 16 色扱い。
        1..=3 => 4,
        _ => return Err(DecodeError::Unsupported(tf!("プレーン数 {planes}", "{planes} planes"))),
    };
    let colors = 1usize << color_bits;

    let palette: Vec<[u8; 3]> = if mode & 0x80 != 0 {
        default_palette(colors)
    } else {
        let bytes = d
            .get(p..p + colors * 3)
            .ok_or_else(|| DecodeError::Corrupt(t("パレットが途中で切れています", "the palette is cut off").into()))?;
        p += colors * 3;
        bytes.chunks_exact(3).map(|c| [c[0], c[1], c[2]]).collect()
    };

    let mut br = BitReader::new(&d[p..]);
    let mut table = ColorTable::new(colors);
    let w = width as usize;
    let total = w * height as usize;

    let indices: Vec<u16> = if w <= 2 {
        // 特殊ケース: 色データのみを全ドット分
        let mut out = Vec::with_capacity(total);
        let mut left = 0u16;
        for _ in 0..total {
            left = table.read(&mut br, left, color_bits);
            out.push(left);
        }
        out
    } else {
        expand(&mut br, &mut table, color_bits, w, total)
    };

    let mut out = Decoded::new(RgbaImage::from_indexed(width, height, &indices, &palette));
    // 「縦方向を n/m 倍するとドットがほぼ正方形」→ ドットの横:縦 = m:n
    out.aspect = PixelAspect::new(ratio_m, ratio_n);
    out.comment = (!comment.is_empty()).then_some(comment);
    if br.overrun_bits() > 64 {
        out.warnings.push(t("データが途中で切れています", "The data is cut off").to_string());
    }
    Ok(out)
}

/// 通常の展開。
fn expand(
    br: &mut BitReader<'_>,
    table: &mut ColorTable,
    color_bits: u32,
    w: usize,
    total: usize,
) -> Vec<u16> {
    // 先頭に仮想の 2 ラインを置き、末尾にはみ出し用の余白を取る。
    let base = 2 * w;
    let end = base + total;
    let mut buf = vec![0u16; end + 2];

    // 1) 左上の 2 ドットの色。上 2 ラインをそれで満たす。
    let c0 = table.read(br, 0, color_bits);
    let c1 = table.read(br, c0, color_bits);
    for (i, v) in buf[..base].iter_mut().enumerate() {
        *v = if i % 2 == 0 { c0 } else { c1 };
    }

    let mut pos = base;
    let mut prev_position: Option<u32> = None;
    // 壊れたデータで止まらなくならないよう、読み過ぎたら打ち切る。
    while pos < end && br.overrun_bits() < 1 << 16 {
        let position = read_position(br);
        if Some(position) == prev_position {
            // 前回と同じ位置 → 色を直接記録
            loop {
                let a = table.read(br, buf[pos - 1], color_bits);
                buf[pos] = a;
                let b = table.read(br, a, color_bits);
                buf[pos + 1] = b;
                pos += 2;
                if pos >= end || br.bit() == 0 {
                    break;
                }
            }
            prev_position = None;
        } else {
            let len = read_length(br) as usize * 2;
            let offset = match position {
                // 位置0: 1 単位前の 2 ドットが同じ色なら 2 ドット左、違えば 4 ドット左
                0 => {
                    if buf[pos - 1] == buf[pos - 2] {
                        2
                    } else {
                        4
                    }
                }
                1 => w,         // 1 ライン上
                2 => 2 * w,     // 2 ライン上
                3 => w - 1,     // 1 ライン上の 1 ドット右
                _ => w + 1,     // 1 ライン上の 1 ドット左
            };
            for _ in 0..len {
                if pos >= end {
                    break;
                }
                buf[pos] = buf[pos - offset];
                pos += 1;
            }
            prev_position = Some(position);
        }
    }
    buf[base..end].to_vec()
}

/// 位置: 00→0, 01→1, 10→2, 110→3, 111→4
fn read_position(br: &mut BitReader<'_>) -> u32 {
    let a = br.bit();
    let b = br.bit();
    match (a, b) {
        (0, b) => b,
        (1, 0) => 2,
        _ => 3 + br.bit(),
    }
}

/// 長さ: 0→1, 10x→2〜3, 110xx→4〜7, 1110xxx→8〜15 …
fn read_length(br: &mut BitReader<'_>) -> u32 {
    let mut n = 0;
    while n < 30 && br.bit() == 1 {
        n += 1;
    }
    if n == 0 {
        1
    } else {
        (1 << n) + br.bits(n)
    }
}

/// 「1 ドット左の色」ごとの、最近使った順の色表。
struct ColorTable {
    colors: usize,
    /// rows[left][k] = k 番目に新しい色
    rows: Vec<Vec<u16>>,
}

impl ColorTable {
    fn new(colors: usize) -> Self {
        // 初期値: 1 ドット左の色 L の行は、新しい順に L, L-1, L-2, …
        let rows = (0..colors)
            .map(|l| (0..colors).map(|k| ((l + colors - k) % colors) as u16).collect())
            .collect();
        Self { colors, rows }
    }

    fn read(&mut self, br: &mut BitReader<'_>, left: u16, color_bits: u32) -> u16 {
        let k = read_color_index(br, color_bits) as usize;
        let row = &mut self.rows[left as usize % self.colors];
        let k = k.min(row.len() - 1);
        let c = row.remove(k);
        row.insert(0, c);
        c
    }
}

/// 何番目に新しいか:
/// 1x→0〜1, 00x→2〜3, 010xx→4〜7, 011xxx→8〜15（16 色）
/// 256 色は 0110xxx→8〜15, 01110xxxx→16〜31, …, 0111111xxxxxxx→128〜255
fn read_color_index(br: &mut BitReader<'_>, color_bits: u32) -> u32 {
    if br.bit() == 1 {
        return br.bit();
    }
    if br.bit() == 0 {
        return 2 + br.bit();
    }
    // "01" の後: 1 が続く数 k（最大 color_bits - 3）
    let max_k = color_bits.saturating_sub(3);
    let mut k = 0;
    while k < max_k && br.bit() == 1 {
        k += 1;
    }
    (1 << (k + 2)) + br.bits(k + 2)
}

fn default_palette(colors: usize) -> Vec<[u8; 3]> {
    if colors == 16 {
        // 資料の表: 各色 0 / 7 / F（16 段階）。F は FF とみなす。
        (0..16u8)
            .map(|i| {
                let level = if i & 8 != 0 { 0xFF } else { 0x77 };
                let on = |bit: u8| if i & bit != 0 { level } else { 0 };
                [on(2), on(4), on(1)]
            })
            .collect()
    } else {
        // GGGRRRBB
        (0..256u32)
            .map(|i| {
                [
                    expand_bits((i >> 2) & 7, 3),
                    expand_bits((i >> 5) & 7, 3),
                    expand_bits(i & 3, 2),
                ]
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// テスト用のビット書き込み器。
    #[derive(Default)]
    struct BitWriter {
        bytes: Vec<u8>,
        n: u32,
    }
    impl BitWriter {
        fn put(&mut self, v: u32, bits: u32) {
            for i in (0..bits).rev() {
                if self.n % 8 == 0 {
                    self.bytes.push(0);
                }
                let b = (v >> i) & 1;
                *self.bytes.last_mut().unwrap() |= (b as u8) << (7 - self.n % 8);
                self.n += 1;
            }
        }
    }

    fn header(width: u16, height: u16, n: u8, m: u8) -> Vec<u8> {
        let mut f = b"Pihi\x1A\x00".to_vec();
        f.extend_from_slice(&[0x00, n, m, 4]);
        f.extend_from_slice(b"TEST");
        f.extend_from_slice(&0u16.to_be_bytes());
        f.extend_from_slice(&width.to_be_bytes());
        f.extend_from_slice(&height.to_be_bytes());
        for i in 0..16u8 {
            f.extend_from_slice(&[i, i, i]);
        }
        f
    }

    #[test]
    fn color_index_codes() {
        let mut w = BitWriter::default();
        w.put(0b11, 2); // 1
        w.put(0b000, 3); // 2
        w.put(0b01011, 5); // 4 + 3 = 7
        w.put(0b011101, 6); // 8 + 5 = 13
        let mut r = BitReader::new(&w.bytes);
        assert_eq!(read_color_index(&mut r, 4), 1);
        assert_eq!(read_color_index(&mut r, 4), 2);
        assert_eq!(read_color_index(&mut r, 4), 7);
        assert_eq!(read_color_index(&mut r, 4), 13);
    }

    #[test]
    fn color_table_example_from_document() {
        // 資料の例: 1 ドット左が 5 のとき色 8 は「新しい方から 13 番目」
        let t = ColorTable::new(16);
        assert_eq!(t.rows[5][13], 8);
    }

    #[test]
    fn decodes_copy_from_above() {
        // 4x2 画像。先頭 2 ドット (3,5) が上 2 ラインを満たす。
        // 位置1（1 ライン上）・長さ 4 単位（8 ドット）で全部コピー → 全ライン 3,5,3,5。
        let mut f = header(4, 2, 0, 0);
        let mut w = BitWriter::default();
        // 色 3（左 0 の行: 新しい順に 0,15,14,…,3 は 13 番目 → 011101）
        w.put(0b011101, 6);
        // 色 5（左 3 の行: 3,2,1,0,15,…,5 は 14 番目 → 011110）
        w.put(0b011110, 6);
        w.put(0b01, 2); // 位置1
        w.put(0b11000, 5); // 長さ 4
        w.put(0, 32);
        f.extend_from_slice(&w.bytes);
        let out = decode(&f).unwrap();
        let img = out.image;
        for y in 0..2 {
            for x in 0..4 {
                let c = if x % 2 == 0 { 3 } else { 5 };
                assert_eq!(img.get(x, y), [c, c, c, 255], "({x},{y})");
            }
        }
        assert!(out.warnings.is_empty());
    }

    #[test]
    fn decodes_literal_colors() {
        // 4x1 画像。位置1・長さ1（2 ドットコピー）の後、同じ位置1 → 色を直接 (7,9)。
        let mut f = header(4, 1, 2, 1);
        let mut w = BitWriter::default();
        w.put(0b11, 2); // 色: 左 0 の行の 1 番目 = 15
        w.put(0b10, 2); // 色: 左 15 の行の 0 番目 = 15
        w.put(0b01, 2); // 位置1
        w.put(0b0, 1); // 長さ 1
        w.put(0b01, 2); // 位置1 （前回と同じ → 色）
        // 色 7: 左 15 の行（15 は先頭に来たまま: 15,14,…,7 は 8 番目 → 011000）
        w.put(0b011000, 6);
        // 色 9: 左 7 の行: 7,6,…,0,15,14,…,9 → 14 番目 → 011110
        w.put(0b011110, 6);
        w.put(0, 1); // 続き無し
        w.put(0, 32);
        f.extend_from_slice(&w.bytes);
        let out = decode(&f).unwrap();
        let px: Vec<u8> = (0..4).map(|x| out.image.get(x, 0)[0]).collect();
        assert_eq!(px, [15, 15, 7, 9]);
        // n=2, m=1 → 縦を 2 倍で正方 → ドットは 1:2 の縦長
        assert_eq!(out.aspect, PixelAspect::new(1, 2));
    }
}
