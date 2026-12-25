/// 8bit RGBA の画像。画素は左上から右へ、行ごとに並ぶ。
#[derive(Clone, PartialEq, Eq)]
pub struct RgbaImage {
    width: u32,
    height: u32,
    pixels: Vec<u8>,
}

impl RgbaImage {
    /// 黒（不透明）で埋めた画像を作る。
    pub fn new(width: u32, height: u32) -> Self {
        let len = width as usize * height as usize;
        let mut pixels = Vec::with_capacity(len * 4);
        for _ in 0..len {
            pixels.extend_from_slice(&[0, 0, 0, 255]);
        }
        Self { width, height, pixels }
    }

    /// 既にある RGBA バイト列から作る。長さが合わなければ `None`。
    pub fn from_raw(width: u32, height: u32, pixels: Vec<u8>) -> Option<Self> {
        (pixels.len() == width as usize * height as usize * 4).then_some(Self {
            width,
            height,
            pixels,
        })
    }

    pub fn width(&self) -> u32 {
        self.width
    }

    pub fn height(&self) -> u32 {
        self.height
    }

    pub fn as_raw(&self) -> &[u8] {
        &self.pixels
    }

    pub fn into_raw(self) -> Vec<u8> {
        self.pixels
    }

    #[inline]
    pub fn put(&mut self, x: u32, y: u32, rgba: [u8; 4]) {
        let i = (y as usize * self.width as usize + x as usize) * 4;
        self.pixels[i..i + 4].copy_from_slice(&rgba);
    }

    #[inline]
    pub fn get(&self, x: u32, y: u32) -> [u8; 4] {
        let i = (y as usize * self.width as usize + x as usize) * 4;
        [
            self.pixels[i],
            self.pixels[i + 1],
            self.pixels[i + 2],
            self.pixels[i + 3],
        ]
    }

    /// 色番号の並び（行優先）とパレットから画像を作る。
    /// パレットの範囲外の番号は黒にする。
    pub fn from_indexed(width: u32, height: u32, indices: &[u16], palette: &[[u8; 3]]) -> Self {
        let mut pixels = Vec::with_capacity(width as usize * height as usize * 4);
        for &i in indices.iter().take(width as usize * height as usize) {
            let [r, g, b] = palette.get(i as usize).copied().unwrap_or([0, 0, 0]);
            pixels.extend_from_slice(&[r, g, b, 255]);
        }
        pixels.resize(width as usize * height as usize * 4, 255);
        Self { width, height, pixels }
    }
}

impl std::fmt::Debug for RgbaImage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RgbaImage")
            .field("width", &self.width)
            .field("height", &self.height)
            .finish_non_exhaustive()
    }
}
