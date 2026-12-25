//! 主要画像形式の読み込みと保存。
//!
//! - image crate: BMP・GIF・JPEG・PNG・TIFF・WebP・ICO・TGA・DDS・QOI・PNM・farbfeld・OpenEXR・HDR
//! - heifer: HEIC/HEIF・AVIF（純 Rust）
//! - pcx: PCX

mod heif;
mod imagers;
mod pcxfmt;
pub mod save;

use rgv_core::Registry;

/// この crate の読み込み部をすべて登録する。
pub fn register(registry: &mut Registry) {
    for d in imagers::decoders() {
        registry.register(d);
    }
    registry.register(Box::new(heif::HeifDecoder));
    registry.register(Box::new(pcxfmt::PcxDecoder));
}
