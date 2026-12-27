use rgv_core::DecodeError;
use ui_text::{t, tf};

/// 「署名 → コメント → $1A → 0 以外のダミー → $00」という、
/// Pi・PIC 共通のコメント部を読み飛ばす。
///
/// `start` はコメントの始まり（署名の直後）。
/// 戻り値は (コメント, 真のコメント終わりの $00 の次の位置)。
pub fn skip_comment(data: &[u8], start: usize) -> Result<(Vec<u8>, usize), DecodeError> {
    let eof = data[start.min(data.len())..]
        .iter()
        .position(|&b| b == 0x1A)
        .map(|i| start + i)
        .ok_or_else(|| DecodeError::Corrupt(t("コメントの終わり($1A)がありません", "the end of the comment ($1A) is missing").into()))?;
    let comment = data[start..eof].to_vec();
    let zero = data[eof + 1..]
        .iter()
        .position(|&b| b == 0)
        .map(|i| eof + 1 + i)
        .ok_or_else(|| DecodeError::Corrupt(t("コメントの終わり($00)がありません", "the end of the comment ($00) is missing").into()))?;
    Ok((comment, zero + 1))
}

pub fn be16(data: &[u8], at: usize) -> Result<u16, DecodeError> {
    data.get(at..at + 2)
        .map(|b| u16::from_be_bytes([b[0], b[1]]))
        .ok_or_else(truncated)
}

pub fn le16(data: &[u8], at: usize) -> Result<u16, DecodeError> {
    data.get(at..at + 2)
        .map(|b| u16::from_le_bytes([b[0], b[1]]))
        .ok_or_else(truncated)
}

pub fn le32(data: &[u8], at: usize) -> Result<u32, DecodeError> {
    data.get(at..at + 4)
        .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
        .ok_or_else(truncated)
}

pub fn byte(data: &[u8], at: usize) -> Result<u8, DecodeError> {
    data.get(at).copied().ok_or_else(truncated)
}

pub fn truncated() -> DecodeError {
    DecodeError::Corrupt(t("ヘッダが途中で切れています", "the header is cut off").into())
}

/// n ビットの値を 8 ビットへ広げる（最大値が 255 になるように）。
pub fn expand_bits(v: u32, bits: u32) -> u8 {
    if bits == 0 {
        return 0;
    }
    if bits >= 8 {
        return (v >> (bits - 8)) as u8;
    }
    let max = (1u32 << bits) - 1;
    ((v & max) * 255 / max) as u8
}

/// 大きすぎる画像を弾く（壊れたヘッダで巨大な領域を確保しないため）。
pub fn check_size(width: u32, height: u32) -> Result<(), DecodeError> {
    const MAX_PIXELS: u64 = 1 << 28;
    if width == 0 || height == 0 {
        return Err(DecodeError::Corrupt(tf!("画像サイズが不正です ({width}x{height})", "invalid image size ({width}x{height})")));
    }
    if width as u64 * height as u64 > MAX_PIXELS {
        return Err(DecodeError::Unsupported(tf!("画像が大きすぎます ({width}x{height})", "the image is too large ({width}x{height})")));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn expands_bits() {
        assert_eq!(expand_bits(31, 5), 255);
        assert_eq!(expand_bits(0, 5), 0);
        assert_eq!(expand_bits(7, 3), 255);
        assert_eq!(expand_bits(0x80, 8), 0x80);
    }

    #[test]
    fn skips_comment() {
        let d = b"Pihello\x1Axx\x00rest";
        let (c, next) = skip_comment(d, 2).unwrap();
        assert_eq!(c, b"hello");
        assert_eq!(&d[next..], b"rest");
    }
}
