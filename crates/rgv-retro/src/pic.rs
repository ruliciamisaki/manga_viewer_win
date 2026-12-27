//! PIC（やなぎさわ氏の形式。X68000 が元祖で、88VA・FM-TOWNS・Mac・汎用の各版がある）。
//!
//! 資料: docs/formats/pic_fmt.txt（'93-9-26）、docs/formats/picl.c（X68k 15bit のおまけローダ）。
//!
//! 圧縮の要点:
//! - 画素を左上から右へ見て、色の変化点どうしの距離（長さ）と、変化点の色を記録する。
//!   画面右端は次のラインの左端に続く。色の初期値は 0。
//! - 変化点から下のラインへ同じ色の変化点が続く「連鎖」を、左2/左1/真下/右1/右2 で記録し、
//!   その点は変化点から外す。展開時は連鎖点を通過したところで現在の色が変わる。
//! - 色数の多い種類では、直近 128 色の LRU キャッシュを使う。

use rgv_core::{BitReader, DecodeError, Decoded, Decoder, PixelAspect, RgbaImage, Sniff, Source};

use crate::common::{be16, byte, check_size, expand_bits, skip_comment};
use ui_text::{t, tf};

pub struct PicDecoder;

impl Decoder for PicDecoder {
    fn id(&self) -> &'static str {
        "pic"
    }

    fn name(&self) -> &'static str {
        "PIC"
    }

    fn extensions(&self) -> &'static [&'static str] {
        &["pic"]
    }

    fn sniff(&self, head: &[u8]) -> Sniff {
        if head.starts_with(b"PIC") && head.iter().take(4096).any(|&b| b == 0x1A) {
            Sniff::Yes
        } else {
            Sniff::No
        }
    }

    fn decode(&self, src: &Source<'_>) -> Result<Decoded, DecodeError> {
        decode(src.data)
    }
}

/// 機種タイプ（ヘッダの下位 4 ビット）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Machine {
    X68k,
    Pc88Va,
    FmTowns,
    Mac,
    Generic,
}

/// 色の並び。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ColorLayout {
    /// パレット番号
    Indexed,
    /// GGGGGRRRRRBBBBBI（X68k の 16bit。15bit 色は I=0 として左に 1 ずらしたもの）
    X68k16,
    /// GGGGGRRRRRBBBBB
    Grb555,
    /// RRRRRGGGGGBBBBB（Mac）
    Rgb555,
    /// GGGRRRBB（88VA 256 色）
    Grb332,
    /// GGGGRRRRBBBB
    Grb444,
    /// GGGGGGRRRRRBBBBB（88VA 64K 色）
    Grb655,
    /// GGGGGGGGRRRRRRRRBBBBBBBB
    Grb888,
}

fn decode(d: &[u8]) -> Result<Decoded, DecodeError> {
    if !d.starts_with(b"PIC") {
        return Err(DecodeError::NotThisFormat);
    }
    let (comment, mut p) = skip_comment(d, 3)?;
    // 予約バイト(0)
    p += 1;
    let type_mode = byte(d, p)?;
    let machine = match type_mode & 0x0F {
        0 => Machine::X68k,
        1 => Machine::Pc88Va,
        2 => Machine::FmTowns,
        3 => Machine::Mac,
        0x0F => Machine::Generic,
        t => return Err(DecodeError::Unsupported(tf!("機種タイプ {t}", "machine type {t}"))),
    };
    let mode = type_mode >> 4;
    let bits = be16(d, p + 1)? as u32;
    let width = be16(d, p + 3)? as u32;
    let height = be16(d, p + 5)? as u32;
    p += 7;
    check_size(width, height)?;

    let mut ext_ratio = None;
    if machine == Machine::Generic {
        // 拡張ヘッダ: セーブ座標 X, Y、本当の比率（上位:下位 = 横:縦）
        let r = be16(d, p + 4)?;
        ext_ratio = Some(PixelAspect::new((r >> 8) as u32, (r & 0xFF) as u32));
        p += 6;
    }

    // 88VA の「一見 64K 色、実は 256 色」
    let va_fake256 = machine == Machine::Pc88Va && bits == 16 && mode & 0b10 != 0;

    let (layout, cached) = match (machine, bits) {
        (Machine::X68k | Machine::FmTowns, 4 | 8) => (ColorLayout::Indexed, false),
        (Machine::X68k | Machine::FmTowns, 15) => (ColorLayout::Grb555, true),
        (Machine::X68k | Machine::FmTowns, 16) => (ColorLayout::X68k16, true),
        (Machine::Pc88Va, 8) => (ColorLayout::Grb332, false),
        (Machine::Pc88Va, 12) => (ColorLayout::Grb444, true),
        (Machine::Pc88Va, 16) if va_fake256 => (ColorLayout::Grb332, true),
        (Machine::Pc88Va, 16) => (ColorLayout::Grb655, true),
        (Machine::Mac, 15) => (ColorLayout::Rgb555, true),
        (Machine::Generic, 1..=8) => (ColorLayout::Indexed, false),
        (Machine::Generic, 12) => (ColorLayout::Grb444, true),
        (Machine::Generic, 15) => (ColorLayout::Grb555, true),
        (Machine::Generic, 16) => (ColorLayout::X68k16, true),
        (Machine::Generic, 24) => (ColorLayout::Grb888, true),
        (m, b) => {
            return Err(DecodeError::Unsupported(tf!("{m:?} の {b} ビット色", "{b}-bit color on {m:?}")));
        }
    };

    // パレット
    let mut palette: Vec<[u8; 3]> = Vec::new();
    let mut br;
    if layout == ColorLayout::Indexed {
        let n = 1usize << bits;
        if machine == Machine::Generic {
            // ビット長(1 バイト)の後、GRB 各ビット長づつ詰めて。圧縮データはその次のビットから。
            let len = byte(d, p)? as u32;
            br = BitReader::new(&d[p + 1..]);
            for _ in 0..n {
                let g = br.bits(len);
                let r = br.bits(len);
                let b = br.bits(len);
                palette.push([expand_bits(r, len), expand_bits(g, len), expand_bits(b, len)]);
            }
        } else {
            // X68k / TOWNS: 16bit GGGGGRRRRRBBBBBI を色数分
            for i in 0..n {
                palette.push(x68k16_to_rgb(be16(d, p + i * 2)? as u32));
            }
            br = BitReader::new(&d[p + n * 2..]);
        }
    } else {
        br = BitReader::new(&d[p.min(d.len())..]);
    }

    let colors = expand(&mut br, width as usize, height as usize, bits, cached);

    let mut warnings = Vec::new();
    if br.overrun_bits() > 64 {
        warnings.push(t("データが途中で切れています", "The data is cut off").to_string());
    }

    let image = if va_fake256 {
        unfold_va_fake256(&colors, width, height)
    } else {
        let mut img = RgbaImage::new(width, height);
        for (i, &c) in colors.iter().enumerate() {
            let [r, g, b] = match layout {
                ColorLayout::Indexed => palette.get(c as usize).copied().unwrap_or([0, 0, 0]),
                l => direct_to_rgb(l, c),
            };
            img.put(i as u32 % width, i as u32 / width, [r, g, b, 255]);
        }
        img
    };

    let aspect = aspect_for(machine, mode, image.width(), image.height(), ext_ratio);
    let mut out = Decoded::new(image);
    out.aspect = aspect;
    out.comment = (!comment.is_empty()).then_some(comment);
    out.warnings = warnings;
    Ok(out)
}

/// 展開本体（picl.c の expand を一般化したもの）。戻り値は行優先の色値。
fn expand(br: &mut BitReader<'_>, w: usize, h: usize, bits: u32, cached: bool) -> Vec<u32> {
    let mut colors = vec![0u32; w * h];
    // 連鎖点（展開前に書き込まれる先の色）
    let mut chain: Vec<Option<u32>> = vec![None; w * h];
    let mut cache = ColorCache::new();

    let mut x: isize = -1;
    let mut y: usize = 0;
    let mut c: u32 = 0;
    let wi = w as isize;

    // 右へ 1 進める。最後を過ぎたら false。
    let advance = |x: &mut isize, y: &mut usize| -> bool {
        *x += 1;
        if *x == wi {
            *y += 1;
            if *y == h {
                return false;
            }
            *x = 0;
        }
        true
    };

    'outer: loop {
        if br.overrun_bits() > 1 << 16 {
            break; // 壊れたデータで延々と回らないように
        }
        let Some(mut l) = read_len(br) else { break };
        // 次の変化点まで
        while l > 1 {
            l -= 1;
            if !advance(&mut x, &mut y) {
                break 'outer;
            }
            let i = y * w + x as usize;
            if let Some(cc) = chain[i].take() {
                c = cc;
            }
            colors[i] = c;
        }
        if !advance(&mut x, &mut y) {
            break;
        }
        // 新しい色
        c = if cached {
            if br.bit() == 0 {
                cache.insert(br.bits(bits))
            } else {
                cache.get(br.bits(7) as usize)
            }
        } else {
            br.bits(bits)
        };
        let i = y * w + x as usize;
        colors[i] = c;
        chain[i] = None;
        // 連鎖
        if br.bit() == 1 {
            let mut cx = x;
            let mut cy = y;
            loop {
                match br.bits(2) {
                    0 => {
                        if br.bit() == 0 {
                            break;
                        }
                        cx += if br.bit() == 0 { -2 } else { 2 };
                    }
                    1 => cx -= 1,
                    2 => {}
                    _ => cx += 1,
                }
                cy += 1;
                if cy < h && (0..wi).contains(&cx) {
                    chain[cy * w + cx as usize] = Some(c);
                }
                if br.overrun_bits() > 1 << 16 {
                    break 'outer;
                }
            }
        }
    }
    colors
}

/// 長さ: 0x→1〜2, 10xx→3〜6, 110xxx→7〜14 …
fn read_len(br: &mut BitReader<'_>) -> Option<u32> {
    let mut a = 1;
    while br.bit() == 1 {
        a += 1;
        if a > 30 {
            return None;
        }
    }
    Some(br.bits(a) + (1 << a) - 1)
}

/// 直近 128 色の LRU キャッシュ（picl.c の table と同じ並べ方）。
/// 番号は「位置」で、色が新しく入ると最も古い位置が置き換わる。
struct ColorCache {
    color: [u32; 128],
    next: [u8; 128],
    prev: [u8; 128],
    newest: u8,
}

impl ColorCache {
    fn new() -> Self {
        let mut s = Self { color: [0; 128], next: [0; 128], prev: [0; 128], newest: 0 };
        for i in 0..128usize {
            s.prev[i] = ((i + 1) % 128) as u8;
            s.next[i] = ((i + 127) % 128) as u8;
        }
        s
    }

    /// 位置 idx の色を取り出し、最新にする。
    fn get(&mut self, idx: usize) -> u32 {
        let idx = idx as u8;
        let cp = self.newest;
        if cp != idx {
            let (ip, inx) = (self.prev[idx as usize], self.next[idx as usize]);
            self.next[ip as usize] = inx;
            self.prev[inx as usize] = ip;
            let cpp = self.prev[cp as usize];
            self.next[cpp as usize] = idx;
            self.prev[idx as usize] = cpp;
            self.prev[cp as usize] = idx;
            self.next[idx as usize] = cp;
            self.newest = idx;
        }
        self.color[idx as usize]
    }

    /// 新しい色を最も古い位置に入れ、最新にする。
    fn insert(&mut self, c: u32) -> u32 {
        self.newest = self.prev[self.newest as usize];
        self.color[self.newest as usize] = c;
        c
    }
}

fn x68k16_to_rgb(v: u32) -> [u8; 3] {
    let i = v & 1;
    let g = ((v >> 11) & 31) << 1 | i;
    let r = ((v >> 6) & 31) << 1 | i;
    let b = ((v >> 1) & 31) << 1 | i;
    [expand_bits(r, 6), expand_bits(g, 6), expand_bits(b, 6)]
}

fn direct_to_rgb(layout: ColorLayout, v: u32) -> [u8; 3] {
    match layout {
        ColorLayout::Indexed => [0, 0, 0],
        ColorLayout::X68k16 => x68k16_to_rgb(v),
        ColorLayout::Grb555 => [
            expand_bits((v >> 5) & 31, 5),
            expand_bits((v >> 10) & 31, 5),
            expand_bits(v & 31, 5),
        ],
        ColorLayout::Rgb555 => [
            expand_bits((v >> 10) & 31, 5),
            expand_bits((v >> 5) & 31, 5),
            expand_bits(v & 31, 5),
        ],
        ColorLayout::Grb332 => [
            expand_bits((v >> 2) & 7, 3),
            expand_bits((v >> 5) & 7, 3),
            expand_bits(v & 3, 2),
        ],
        ColorLayout::Grb444 => [
            expand_bits((v >> 4) & 15, 4),
            expand_bits((v >> 8) & 15, 4),
            expand_bits(v & 15, 4),
        ],
        ColorLayout::Grb655 => [
            expand_bits((v >> 5) & 31, 5),
            expand_bits((v >> 10) & 63, 6),
            expand_bits(v & 31, 5),
        ],
        ColorLayout::Grb888 => [((v >> 8) & 255) as u8, (v >> 16) as u8, (v & 255) as u8],
    }
}

/// 88VA の「一見 64K 色、実は 256 色」を元に戻す。
/// 記録上の 1 ラインの左半分が元の偶数ライン、右半分が奇数ライン。
/// 16bit の上位が元の右のドット、下位が左のドット。
fn unfold_va_fake256(colors: &[u32], w: u32, h: u32) -> RgbaImage {
    let half = (w / 2).max(1);
    let mut img = RgbaImage::new(w, h * 2);
    for sy in 0..h {
        for sx in 0..w {
            let v = colors[(sy * w + sx) as usize];
            let line = sy * 2 + if sx >= half { 1 } else { 0 };
            let dx = (sx % half) * 2;
            for (k, part) in [(0, v & 0xFF), (1, v >> 8)] {
                if dx + k < w && line < h * 2 {
                    let [r, g, b] = direct_to_rgb(ColorLayout::Grb332, part);
                    img.put(dx + k, line, [r, g, b, 255]);
                }
            }
        }
    }
    img
}

/// 1 ドットの縦横比を決める。仕様.md「縦横比（ピクセルアスペクト）補正」に従う。
fn aspect_for(
    machine: Machine,
    mode: u8,
    w: u32,
    h: u32,
    ext_ratio: Option<PixelAspect>,
) -> PixelAspect {
    match machine {
        // X68000 は色数を問わず、画像サイズから表で判断する。
        Machine::X68k => x68k_aspect(w, h),
        Machine::Pc88Va => {
            // 画面いっぱいの表示。基準は 640x400 で 1:1、HR モードは 320x400 で 1:1。
            let (fw, fh) = if mode & 1 != 0 { (320, 400) } else { (640, 400) };
            PixelAspect::new(fw * h, fh * w)
        }
        Machine::FmTowns | Machine::Mac => PixelAspect::SQUARE,
        Machine::Generic => match mode {
            0x0 => PixelAspect::SQUARE,
            0x1 => PixelAspect::new(3, 2), // X68k の 512x512 の比率（表に従い 3:2）
            0xF => ext_ratio.unwrap_or(PixelAspect::SQUARE),
            _ => PixelAspect::SQUARE,
        },
    }
}

/// X68000 の画面モード表（仕様.md）。表に無いサイズは 1:1。
pub fn x68k_aspect(w: u32, h: u32) -> PixelAspect {
    match (w, h) {
        (768, 512) => PixelAspect::SQUARE,
        (512, 512) => PixelAspect::new(3, 2),
        // 256x256 は 31kHz（3:2）とみなす
        (256, 256) => PixelAspect::new(3, 2),
        // 15kHz の表示サイズ 256x240
        (256, 240) => PixelAspect::new(5, 4),
        (640, 480) | (640, 400) => PixelAspect::SQUARE,
        _ => PixelAspect::SQUARE,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
                *self.bytes.last_mut().unwrap() |= (((v >> i) & 1) as u8) << (7 - self.n % 8);
                self.n += 1;
            }
        }
        /// 長さの符号（図５）
        fn len(&mut self, l: u32) {
            let mut a = 1;
            while l + 1 >= 1 << (a + 1) {
                a += 1;
            }
            for _ in 1..a {
                self.put(1, 1);
            }
            self.put(0, 1);
            self.put(l + 1 - (1 << a), a);
        }
    }

    fn header(machine: u8, bits: u16, w: u16, h: u16) -> Vec<u8> {
        let mut f = b"PICcomment\x1A\x00".to_vec();
        f.push(0); // 予約
        f.push(machine);
        f.extend_from_slice(&bits.to_be_bytes());
        f.extend_from_slice(&w.to_be_bytes());
        f.extend_from_slice(&h.to_be_bytes());
        f
    }

    #[test]
    fn length_codes_round_trip() {
        for l in 1..600 {
            let mut w = BitWriter::default();
            w.len(l);
            let mut r = BitReader::new(&w.bytes);
            assert_eq!(read_len(&mut r), Some(l), "l={l}");
        }
    }

    #[test]
    fn cache_matches_picl() {
        let mut c = ColorCache::new();
        // 新しい色は最も古い位置（初期状態では位置 1）に入る
        assert_eq!(c.insert(100), 100);
        assert_eq!(c.newest, 1);
        assert_eq!(c.insert(200), 200);
        assert_eq!(c.newest, 2);
        assert_eq!(c.get(1), 100);
        assert_eq!(c.newest, 1);
        // 次に追い出されるのは最も古い位置 3
        c.insert(300);
        assert_eq!(c.newest, 3);
    }

    /// 4x3 の X68k 15bit 画像:
    /// 左 2 列は色 A、右 2 列は色 B。右側の境界は連鎖で下へ伸ばす。
    #[test]
    fn decodes_chain() {
        let a = 0b11111_00000_00000; // 緑
        let b = 0b00000_11111_00000; // 赤
        let mut f = header(0, 15, 4, 3);
        let mut w = BitWriter::default();
        // (0,0) が最初の変化点（x=-1 から 1 進む）: 長さ 1
        w.len(1);
        w.put(0, 1); // キャッシュミス
        w.put(a, 15);
        // 左端の連鎖: 真下, 真下, 終わり
        w.put(1, 1);
        w.put(0b10, 2);
        w.put(0b10, 2);
        w.put(0b00, 2);
        w.put(0, 1);
        // (2,0) が次の変化点: 長さ 2
        w.len(2);
        w.put(0, 1);
        w.put(b, 15);
        w.put(1, 1);
        w.put(0b10, 2);
        w.put(0b10, 2);
        w.put(0b00, 2);
        w.put(0, 1);
        // 残りは変化点無し: 最後まで（(3,0)〜(3,2) は 9 ドット）長さ 10
        w.len(10);
        w.put(0, 16);
        f.extend_from_slice(&w.bytes);
        let out = decode(&f).unwrap();
        let ga = direct_to_rgb(ColorLayout::Grb555, a);
        let gb = direct_to_rgb(ColorLayout::Grb555, b);
        for y in 0..3 {
            for x in 0..4 {
                let want = if x < 2 { ga } else { gb };
                let got = out.image.get(x, y);
                assert_eq!([got[0], got[1], got[2]], want, "({x},{y})");
            }
        }
        assert_eq!(ga, [0, 255, 0]);
        assert_eq!(gb, [255, 0, 0]);
    }

    #[test]
    fn x68k_table() {
        assert_eq!(x68k_aspect(512, 512), PixelAspect::new(3, 2));
        assert_eq!(x68k_aspect(256, 256), PixelAspect::new(3, 2));
        assert_eq!(x68k_aspect(256, 240), PixelAspect::new(5, 4));
        assert_eq!(x68k_aspect(768, 512), PixelAspect::SQUARE);
        assert_eq!(x68k_aspect(640, 400), PixelAspect::SQUARE);
        assert_eq!(x68k_aspect(300, 200), PixelAspect::SQUARE);
    }

    #[test]
    fn va_aspect() {
        assert_eq!(aspect_for(Machine::Pc88Va, 0, 640, 200, None), PixelAspect::new(1, 2));
        assert_eq!(aspect_for(Machine::Pc88Va, 0, 640, 400, None), PixelAspect::SQUARE);
        assert_eq!(aspect_for(Machine::Pc88Va, 1, 320, 400, None), PixelAspect::SQUARE);
    }
}
