//! 本体と補助プログラムの間のやりとり（標準入出力、リトルエンディアン）。
//!
//! 依頼:
//! - `LIST`  : プラグインのパス → 情報（版・拡張子・説明）
//! - `DECODE`: プラグインのパス、ファイル名、中身 → RGBA 画像
//!
//! 返事は先頭 1 バイトが 0 なら成功、1 なら失敗（続いてエラー文）。

use std::io::{self, Read, Write};

pub const CMD_LIST: u8 = 1;
pub const CMD_DECODE: u8 = 2;
pub const CMD_QUIT: u8 = 3;

pub const OK: u8 = 0;
pub const ERR: u8 = 1;
/// このプラグインでは読めない形式（IsSupported が 0）
pub const NOT_SUPPORTED: u8 = 2;

/// プラグインの情報。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PluginInfo {
    /// API の版（"00IN" など）
    pub api: String,
    /// プラグイン名・作者など（GetPluginInfo(1)）
    pub about: String,
    /// (拡張子の並び "*.mag;*.mki", 説明) の組
    pub formats: Vec<(String, String)>,
}

impl PluginInfo {
    /// 小文字の拡張子（ドット無し）。"*.*" のような何でも屋は除く。
    pub fn extensions(&self) -> Vec<String> {
        let mut v: Vec<String> = self
            .formats
            .iter()
            .flat_map(|(pat, _)| pat.split(';'))
            .filter_map(|p| p.trim().strip_prefix("*."))
            .filter(|e| !e.is_empty() && *e != "*")
            .map(|e| e.to_ascii_lowercase())
            .collect();
        v.sort();
        v.dedup();
        v
    }
}

pub fn write_u8(w: &mut impl Write, v: u8) -> io::Result<()> {
    w.write_all(&[v])
}

pub fn write_u32(w: &mut impl Write, v: u32) -> io::Result<()> {
    w.write_all(&v.to_le_bytes())
}

pub fn write_bytes(w: &mut impl Write, b: &[u8]) -> io::Result<()> {
    write_u32(w, b.len() as u32)?;
    w.write_all(b)
}

pub fn write_str(w: &mut impl Write, s: &str) -> io::Result<()> {
    write_bytes(w, s.as_bytes())
}

pub fn read_u8(r: &mut impl Read) -> io::Result<u8> {
    let mut b = [0u8; 1];
    r.read_exact(&mut b)?;
    Ok(b[0])
}

pub fn read_u32(r: &mut impl Read) -> io::Result<u32> {
    let mut b = [0u8; 4];
    r.read_exact(&mut b)?;
    Ok(u32::from_le_bytes(b))
}

pub fn read_bytes(r: &mut impl Read) -> io::Result<Vec<u8>> {
    let n = read_u32(r)? as usize;
    let mut v = vec![0u8; n];
    r.read_exact(&mut v)?;
    Ok(v)
}

pub fn read_str(r: &mut impl Read) -> io::Result<String> {
    String::from_utf8(read_bytes(r)?).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
}

pub fn write_info(w: &mut impl Write, info: &PluginInfo) -> io::Result<()> {
    write_str(w, &info.api)?;
    write_str(w, &info.about)?;
    write_u32(w, info.formats.len() as u32)?;
    for (p, d) in &info.formats {
        write_str(w, p)?;
        write_str(w, d)?;
    }
    Ok(())
}

pub fn read_info(r: &mut impl Read) -> io::Result<PluginInfo> {
    let api = read_str(r)?;
    let about = read_str(r)?;
    let n = read_u32(r)? as usize;
    let mut formats = Vec::with_capacity(n.min(256));
    for _ in 0..n {
        formats.push((read_str(r)?, read_str(r)?));
    }
    Ok(PluginInfo { api, about, formats })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn info_round_trip_and_extensions() {
        let info = PluginInfo {
            api: "00IN".into(),
            about: "MAG loader".into(),
            formats: vec![("*.MAG;*.mki".into(), "MAG".into()), ("*.*".into(), "all".into())],
        };
        let mut buf = Vec::new();
        write_info(&mut buf, &info).unwrap();
        assert_eq!(read_info(&mut buf.as_slice()).unwrap(), info);
        assert_eq!(info.extensions(), ["mag", "mki"]);
    }
}
