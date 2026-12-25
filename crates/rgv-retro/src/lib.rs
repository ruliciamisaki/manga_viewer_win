//! 国産レトロ画像形式の読み込み。
//!
//! 各形式は手元の一次資料（`docs/formats/`）から書き起こしている。
//! - MAG: MAGBIBLE.DOC と 正誤表01.DOC（Woody RINN 氏）
//! - Pi : PITECH.TXT（やなぎさわ氏）
//! - PIC: pic_fmt.txt と picl.c（やなぎさわ氏）

mod common;
pub mod mag;
pub mod pi;
pub mod pic;

use rgv_core::Registry;

/// この crate の読み込み部をすべて登録する。
pub fn register(registry: &mut Registry) {
    registry.register(Box::new(mag::MagDecoder));
    registry.register(Box::new(pi::PiDecoder));
    registry.register(Box::new(pic::PicDecoder));
}
