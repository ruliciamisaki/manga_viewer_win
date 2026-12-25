/// 1 ドットの横:縦の比（ピクセルアスペクト）。
///
/// `x:y` は「1 ドットの幅 : 1 ドットの高さ」。
/// 例: X68000 の 512x512 モードは 3:2（横長のドット）、
/// PC-98 の 200 ライン（MAG の 200 ラインフラグ）は 1:2（縦長のドット）。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct PixelAspect {
    pub x: u32,
    pub y: u32,
}

impl PixelAspect {
    pub const SQUARE: Self = Self { x: 1, y: 1 };

    /// 比を作る。どちらかが 0 なら 1:1 とみなす。
    pub fn new(x: u32, y: u32) -> Self {
        if x == 0 || y == 0 {
            return Self::SQUARE;
        }
        let g = gcd(x, y);
        Self { x: x / g, y: y / g }
    }

    pub fn is_square(self) -> bool {
        self.x == self.y
    }

    /// 補正後の表示サイズ。縮めずに、広がる方向へ引き伸ばす。
    /// 横長のドット（x > y）なら横を x/y 倍、縦長のドット（y > x）なら縦を y/x 倍する。
    pub fn corrected_size(self, width: u32, height: u32) -> (u32, u32) {
        if self.x > self.y {
            (scale_round(width, self.x, self.y), height)
        } else if self.y > self.x {
            (width, scale_round(height, self.y, self.x))
        } else {
            (width, height)
        }
    }
}

impl Default for PixelAspect {
    fn default() -> Self {
        Self::SQUARE
    }
}

fn gcd(mut a: u32, mut b: u32) -> u32 {
    while b != 0 {
        let t = a % b;
        a = b;
        b = t;
    }
    a
}

fn scale_round(v: u32, num: u32, den: u32) -> u32 {
    ((v as u64 * num as u64 + den as u64 / 2) / den as u64).max(1) as u32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reduces_and_defaults() {
        assert_eq!(PixelAspect::new(6, 4), PixelAspect { x: 3, y: 2 });
        assert_eq!(PixelAspect::new(0, 5), PixelAspect::SQUARE);
    }

    #[test]
    fn stretches_the_wider_way() {
        // X68000 512x512 (3:2) は横に伸ばす
        assert_eq!(PixelAspect::new(3, 2).corrected_size(512, 512), (768, 512));
        // 15kHz 256x240 (5:4)
        assert_eq!(PixelAspect::new(5, 4).corrected_size(256, 240), (320, 240));
        // 200 ライン（縦長ドット）は縦に伸ばす
        assert_eq!(PixelAspect::new(1, 2).corrected_size(640, 200), (640, 400));
        assert_eq!(PixelAspect::SQUARE.corrected_size(10, 20), (10, 20));
    }
}
