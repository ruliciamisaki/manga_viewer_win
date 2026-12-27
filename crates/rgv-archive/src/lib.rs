//! ZIP・LZH の展開。
//!
//! 仕様.md: 1 つの LZH/ZIP を読み込むと、展開したファイル群を「次へ」「前へ」の対象にする。
//! 書庫は丸ごとメモリに展開する（画像の書庫は概して小さいため）。
//! 昔の書庫のファイル名は Shift_JIS が多いので、UTF-8 として読めなければ Shift_JIS とみなす。

use std::io::{Cursor, Read};

use rgv_core::SiblingProvider;
use ui_text::tf;

/// 書庫の中の 1 ファイル。
#[derive(Clone, Debug)]
pub struct Entry {
    /// 書庫内のパス（区切りは '/'）。
    pub path: String,
    pub data: Vec<u8>,
}

impl Entry {
    /// パスの最後の部分（ファイル名）。
    pub fn file_name(&self) -> &str {
        self.path.rsplit('/').next().unwrap_or(&self.path)
    }

    fn dir(&self) -> &str {
        self.path.rsplit_once('/').map_or("", |(d, _)| d)
    }
}

/// 展開した書庫。
#[derive(Clone, Debug, Default)]
pub struct Archive {
    pub entries: Vec<Entry>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Zip,
    Lzh,
}

/// 先頭と拡張子から書庫の種類を判定する。
pub fn detect(data: &[u8], file_name: &str) -> Option<Kind> {
    if data.starts_with(b"PK\x03\x04") || data.starts_with(b"PK\x05\x06") {
        return Some(Kind::Zip);
    }
    // LHA: 2 バイト目から "-lh?-" / "-lz?-"
    if data.len() > 7 && data[2] == b'-' && data[6] == b'-' && (&data[3..5] == b"lh" || &data[3..5] == b"lz") {
        return Some(Kind::Lzh);
    }
    let lower = file_name.to_ascii_lowercase();
    if lower.ends_with(".zip") {
        Some(Kind::Zip)
    } else if lower.ends_with(".lzh") || lower.ends_with(".lha") {
        Some(Kind::Lzh)
    } else {
        None
    }
}

/// 書庫を展開する。フォルダの項目は含めない。
pub fn extract(data: &[u8], kind: Kind) -> Result<Archive, String> {
    match kind {
        Kind::Zip => extract_zip(data),
        Kind::Lzh => extract_lzh(data),
    }
}

fn extract_zip(data: &[u8]) -> Result<Archive, String> {
    let mut zip = zip::ZipArchive::new(Cursor::new(data)).map_err(|e| e.to_string())?;
    let mut entries = Vec::new();
    for i in 0..zip.len() {
        let mut f = zip.by_index(i).map_err(|e| e.to_string())?;
        if f.is_dir() {
            continue;
        }
        let path = decode_name(f.name_raw());
        let mut buf = Vec::with_capacity(f.size() as usize);
        f.read_to_end(&mut buf).map_err(|e| format!("{path}: {e}"))?;
        entries.push(Entry { path, data: buf });
    }
    Ok(Archive { entries })
}

fn extract_lzh(data: &[u8]) -> Result<Archive, String> {
    let mut lha = delharc::LhaDecodeReader::new(Cursor::new(data)).map_err(|e| e.to_string())?;
    let mut entries = Vec::new();
    loop {
        let header = lha.header();
        let is_dir = header.is_directory();
        let path = lzh_path(header);
        if !is_dir {
            if !lha.is_decoder_supported() {
                return Err(tf!("{path}: 対応していない圧縮方式です", "{path}: unsupported compression method"));
            }
            let mut buf = Vec::new();
            lha.read_to_end(&mut buf).map_err(|e| format!("{path}: {e}"))?;
            lha.crc_check().map_err(|e| format!("{path}: {e}"))?;
            entries.push(Entry { path, data: buf });
        }
        if !lha.next_file().map_err(|e| e.to_string())? {
            break;
        }
    }
    Ok(Archive { entries })
}

/// LHA の見出しからパスを作る。ディレクトリ部の区切りは $FF または '\'。
fn lzh_path(header: &delharc::LhaHeader) -> String {
    // 拡張ヘッダ $01 = ファイル名、$02 = ディレクトリ名（区切り $FF）
    let mut dir: Vec<u8> = Vec::new();
    let mut name: Option<Vec<u8>> = None;
    for ext in header.iter_extra() {
        match ext {
            [0x01, data @ ..] => name = Some(data.to_vec()),
            [0x02, data @ ..] => {
                dir = data.iter().map(|&b| if b == 0xFF { b'/' } else { b }).collect();
            }
            _ => {}
        }
    }
    let name = name.unwrap_or_else(|| {
        let f = &header.filename;
        let end = f.iter().position(|&b| b == 0).unwrap_or(f.len());
        f[..end].to_vec()
    });
    let mut raw = dir;
    if !raw.is_empty() && raw.last() != Some(&b'/') {
        raw.push(b'/');
    }
    raw.extend_from_slice(&name);
    decode_name(&raw)
}

/// UTF-8 として正しければそのまま、だめなら Shift_JIS として読む。区切りは '/' にそろえる。
pub fn decode_name(raw: &[u8]) -> String {
    let s = match std::str::from_utf8(raw) {
        Ok(s) => s.to_string(),
        Err(_) => encoding_rs::SHIFT_JIS.decode(raw).0.into_owned(),
    };
    // Shift_JIS の 2 バイト目に '\'(0x5C) が来ることがあるが、上で文字に直した後なので安全に置き換えられる
    s.replace('\\', "/")
}

impl Archive {
    /// 同じフォルダにある関連ファイルを読む口。
    pub fn siblings_of<'a>(&'a self, entry: &'a Entry) -> impl SiblingProvider + 'a {
        ArchiveSiblings { archive: self, dir: entry.dir() }
    }
}

struct ArchiveSiblings<'a> {
    archive: &'a Archive,
    dir: &'a str,
}

impl SiblingProvider for ArchiveSiblings<'_> {
    fn read_sibling(&self, file_name: &str) -> Option<Vec<u8>> {
        self.archive
            .entries
            .iter()
            .find(|e| e.dir() == self.dir && e.file_name().eq_ignore_ascii_case(file_name))
            .map(|e| e.data.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_sjis_names() {
        // "画像\テスト.mag" を Shift_JIS で
        let (raw, _, _) = encoding_rs::SHIFT_JIS.encode("画像\\テスト.mag");
        assert_eq!(decode_name(&raw), "画像/テスト.mag");
        // "表" は 2 バイト目が 0x5C
        let (raw, _, _) = encoding_rs::SHIFT_JIS.encode("表.pi");
        assert_eq!(decode_name(&raw), "表.pi");
    }

    #[test]
    fn zip_round_trip() {
        use std::io::Write;
        let mut buf = Cursor::new(Vec::new());
        {
            let mut w = zip::ZipWriter::new(&mut buf);
            let opt = zip::write::SimpleFileOptions::default();
            w.add_directory("dir/", opt).unwrap();
            w.start_file("dir/a.q0", opt).unwrap();
            w.write_all(b"AAA").unwrap();
            w.start_file("dir/A.FAL", opt).unwrap();
            w.write_all(b"FFF").unwrap();
            w.finish().unwrap();
        }
        let data = buf.into_inner();
        assert_eq!(detect(&data, "x.bin"), Some(Kind::Zip));
        let ar = extract(&data, Kind::Zip).unwrap();
        assert_eq!(ar.entries.len(), 2);
        let q0 = &ar.entries[0];
        assert_eq!(q0.file_name(), "a.q0");
        let sib = ar.siblings_of(q0);
        assert_eq!(sib.read_sibling("a.fal").as_deref(), Some(&b"FFF"[..]));
    }
}
