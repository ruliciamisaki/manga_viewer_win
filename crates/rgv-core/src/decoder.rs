use crate::{PixelAspect, RgbaImage};
use ui_text::{t, tf};

/// 読み込み結果。
#[derive(Debug, Clone)]
pub struct Decoded {
    pub image: RgbaImage,
    /// ファイルから判った 1 ドットの縦横比。判らなければ 1:1。
    pub aspect: PixelAspect,
    /// ファイル内のコメント（生のバイト列。昔の形式はたいてい Shift_JIS）。
    pub comment: Option<Vec<u8>>,
    /// 読めはしたが気になる点（データ不足など）。
    pub warnings: Vec<String>,
}

impl Decoded {
    pub fn new(image: RgbaImage) -> Self {
        Self { image, aspect: PixelAspect::SQUARE, comment: None, warnings: Vec::new() }
    }
}

/// 読み込みの失敗。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DecodeError {
    /// この形式ではない。
    NotThisFormat,
    /// この形式だが、この種類（色数・機種など）には対応していない。
    Unsupported(String),
    /// データが壊れている、または足りない。
    Corrupt(String),
    /// 関連ファイル（.fal など）が見つからない。
    MissingSibling(String),
}

impl std::fmt::Display for DecodeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotThisFormat => f.write_str(t("この形式のファイルではありません", "The file is not in this format")),
            Self::Unsupported(s) => f.write_str(&tf!("対応していない種類です: {s}", "Unsupported variant: {s}")),
            Self::Corrupt(s) => f.write_str(&tf!("データが壊れています: {s}", "The data is damaged: {s}")),
            Self::MissingSibling(s) => f.write_str(&tf!("関連ファイルが見つかりません: {s}", "A companion file is missing: {s}")),
        }
    }
}

impl std::error::Error for DecodeError {}

/// 同じ場所にある関連ファイルを読む口。
/// 通常のフォルダでも、ZIP/LZH の中でも同じように使えるようにするためのもの。
pub trait SiblingProvider {
    /// `file_name`（ファイル名のみ。大文字小文字は区別しない）を読む。
    fn read_sibling(&self, file_name: &str) -> Option<Vec<u8>>;
}

/// 関連ファイルを持たない読み込み元。
pub struct NoSiblings;

impl SiblingProvider for NoSiblings {
    fn read_sibling(&self, _file_name: &str) -> Option<Vec<u8>> {
        None
    }
}

/// 読み込み元。
pub struct Source<'a> {
    pub data: &'a [u8],
    /// ファイル名（拡張子の判定や関連ファイル名の組み立てに使う）。
    pub file_name: Option<&'a str>,
    pub siblings: &'a dyn SiblingProvider,
}

impl<'a> Source<'a> {
    pub fn new(data: &'a [u8]) -> Self {
        Self { data, file_name: None, siblings: &NoSiblings }
    }

    pub fn with_name(mut self, file_name: &'a str) -> Self {
        self.file_name = Some(file_name);
        self
    }

    pub fn with_siblings(mut self, siblings: &'a dyn SiblingProvider) -> Self {
        self.siblings = siblings;
        self
    }

    /// 小文字にした拡張子（ドット無し）。
    pub fn extension(&self) -> Option<String> {
        let name = self.file_name?;
        let base = name.rsplit(['/', '\\']).next().unwrap_or(name);
        let (_, ext) = base.rsplit_once('.')?;
        Some(ext.to_ascii_lowercase())
    }
}

/// 先頭バイトを見た判定結果。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Sniff {
    /// 違う。
    No,
    /// 中身では判らない（ヘッダの無い形式など）。拡張子で判断する。
    Unknown,
    /// 中身からこの形式と判る。
    Yes,
}

/// 形式ごとの読み込み部の共通の型。
pub trait Decoder: Send + Sync {
    /// 設定などで使う固定の識別子（例: "mag"）。
    fn id(&self) -> &'static str;
    /// 表示名（例: "MAG (MAKI02)"）。
    fn name(&self) -> &'static str;
    /// 小文字の拡張子（ドット無し）。
    fn extensions(&self) -> &'static [&'static str];
    /// 先頭部分からこの形式か判定する。
    fn sniff(&self, head: &[u8]) -> Sniff;
    /// 読み込む。
    fn decode(&self, src: &Source<'_>) -> Result<Decoded, DecodeError>;
}

/// 読み込み部の登録一覧。
#[derive(Default)]
pub struct Registry {
    decoders: Vec<Box<dyn Decoder>>,
}

impl Registry {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn register(&mut self, decoder: Box<dyn Decoder>) {
        self.decoders.push(decoder);
    }

    pub fn decoders(&self) -> impl Iterator<Item = &dyn Decoder> {
        self.decoders.iter().map(|d| d.as_ref())
    }

    pub fn by_id(&self, id: &str) -> Option<&dyn Decoder> {
        self.decoders().find(|d| d.id() == id)
    }

    /// 読めそうな読み込み部を、有望な順に返す。
    /// 中身で判るもの → 中身では判らないが拡張子が合うもの、の順。
    pub fn candidates(&self, src: &Source<'_>) -> Vec<&dyn Decoder> {
        let ext = src.extension();
        let ext_match = |d: &&dyn Decoder| {
            ext.as_deref().is_some_and(|e| d.extensions().contains(&e))
        };
        let mut yes_ext = Vec::new();
        let mut yes = Vec::new();
        let mut unknown_ext = Vec::new();
        for d in self.decoders() {
            match d.sniff(src.data) {
                Sniff::Yes if ext_match(&d) => yes_ext.push(d),
                Sniff::Yes => yes.push(d),
                Sniff::Unknown if ext_match(&d) => unknown_ext.push(d),
                _ => {}
            }
        }
        yes_ext.into_iter().chain(yes).chain(unknown_ext).collect()
    }

    /// 有望な順に試し、最初に読めた結果を返す。
    pub fn decode(&self, src: &Source<'_>) -> Result<Decoded, DecodeError> {
        let mut last = DecodeError::NotThisFormat;
        for d in self.candidates(src) {
            match d.decode(src) {
                Ok(v) => return Ok(v),
                Err(e) => last = e,
            }
        }
        Err(last)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fake(&'static str, &'static [&'static str], &'static [u8]);
    impl Decoder for Fake {
        fn id(&self) -> &'static str {
            self.0
        }
        fn name(&self) -> &'static str {
            self.0
        }
        fn extensions(&self) -> &'static [&'static str] {
            self.1
        }
        fn sniff(&self, head: &[u8]) -> Sniff {
            if self.2.is_empty() {
                Sniff::Unknown
            } else if head.starts_with(self.2) {
                Sniff::Yes
            } else {
                Sniff::No
            }
        }
        fn decode(&self, _src: &Source<'_>) -> Result<Decoded, DecodeError> {
            Ok(Decoded::new(RgbaImage::new(1, 1)))
        }
    }

    #[test]
    fn orders_candidates() {
        let mut r = Registry::new();
        r.register(Box::new(Fake("raw", &["q0"], b"")));
        r.register(Box::new(Fake("mag", &["mag"], b"MAKI02")));
        r.register(Box::new(Fake("pi", &["pi"], b"Pi")));
        let data = b"MAKI02  ...";
        let src = Source::new(data).with_name("C:\\a\\B.MAG");
        let ids: Vec<_> = r.candidates(&src).iter().map(|d| d.id()).collect();
        assert_eq!(ids, ["mag"]);
        let src = Source::new(b"xx").with_name("x.Q0");
        let ids: Vec<_> = r.candidates(&src).iter().map(|d| d.id()).collect();
        assert_eq!(ids, ["raw"]);
    }
}
