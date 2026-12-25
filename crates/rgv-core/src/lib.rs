//! RGV の中核: 画像の共通型、読み込み部（デコーダ）の共通の型と登録一覧、縦横比補正。
//!
//! 形式ごとの読み込み部は [`Decoder`] を実装し、[`Registry`] に登録するだけで
//! 対応形式を増やせる。1 枚の画像が複数ファイルからなる形式（Q0 の .rgb + .fal など）
//! のために、[`Source`] から同じ場所の関連ファイルを読めるようにしてある。

mod aspect;
mod bits;
mod decoder;
mod image;

pub use aspect::PixelAspect;
pub use bits::BitReader;
pub use decoder::{
    DecodeError, Decoded, Decoder, NoSiblings, Registry, Sniff, Source, SiblingProvider,
};
pub use image::RgbaImage;
