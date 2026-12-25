/// 上位ビットから順に読むビット読み取り器。
///
/// データの終わりを過ぎて読むと 0 を返し、読み過ぎたビット数を数える。
/// 昔の形式は末尾がちょうどで終わらないことがあるため、読み過ぎ自体は
/// エラーにせず、呼び出し側が [`BitReader::overrun_bits`] で判断する。
#[derive(Clone, Debug)]
pub struct BitReader<'a> {
    data: &'a [u8],
    pos: usize,
    bit: u32,
    overrun: u64,
}

impl<'a> BitReader<'a> {
    pub fn new(data: &'a [u8]) -> Self {
        Self { data, pos: 0, bit: 0, overrun: 0 }
    }

    /// 1 ビット読む。
    #[inline]
    pub fn bit(&mut self) -> u32 {
        match self.data.get(self.pos) {
            Some(&b) => {
                let v = (b >> (7 - self.bit)) & 1;
                self.bit += 1;
                if self.bit == 8 {
                    self.bit = 0;
                    self.pos += 1;
                }
                v as u32
            }
            None => {
                self.overrun += 1;
                0
            }
        }
    }

    /// `n` ビット（32 以下）を読む。
    #[inline]
    pub fn bits(&mut self, n: u32) -> u32 {
        debug_assert!(n <= 32);
        let mut v: u64 = 0;
        for _ in 0..n {
            v = (v << 1) | self.bit() as u64;
        }
        v as u32
    }

    /// 終わりを過ぎて読んだビット数。
    pub fn overrun_bits(&self) -> u64 {
        self.overrun
    }

    /// 次に読むバイト位置（端数のビットは切り捨て）。
    pub fn byte_pos(&self) -> usize {
        self.pos
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_msb_first() {
        let mut r = BitReader::new(&[0b1010_0000, 0xFF]);
        assert_eq!(r.bit(), 1);
        assert_eq!(r.bit(), 0);
        assert_eq!(r.bits(2), 0b10);
        assert_eq!(r.bits(8), 0b0000_1111);
        assert_eq!(r.bits(4), 0b1111);
        assert_eq!(r.overrun_bits(), 0);
        assert_eq!(r.bits(3), 0);
        assert_eq!(r.overrun_bits(), 3);
    }
}
