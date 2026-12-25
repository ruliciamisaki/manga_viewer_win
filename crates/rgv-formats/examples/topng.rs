//! 開発用: 画像を読んで PNG に書き出す（読み込み部の確認用）。
//!   cargo run -p rgv-formats --example topng -- 出力フォルダ ファイル...
use std::path::Path;

use rgv_core::{Registry, Source};
use rgv_formats::save::{save, SaveFormat};

fn main() {
    let mut args = std::env::args().skip(1);
    let out = args.next().expect("出力フォルダ");
    std::fs::create_dir_all(&out).unwrap();
    let mut r = Registry::new();
    rgv_formats::register(&mut r);
    rgv_retro::register(&mut r);
    for f in args {
        let p = Path::new(&f);
        let name = p.file_name().unwrap().to_string_lossy().into_owned();
        let data = std::fs::read(p).unwrap();
        let src = Source::new(&data).with_name(&name);
        let ids: Vec<_> = r.candidates(&src).iter().map(|d| d.id()).collect();
        match r.decode(&src) {
            Ok(d) => {
                let (cw, ch) = d.aspect.corrected_size(d.image.width(), d.image.height());
                let comment = d
                    .comment
                    .as_ref()
                    .map(|c| encoding_rs::SHIFT_JIS.decode(c).0.trim().to_string())
                    .unwrap_or_default();
                println!(
                    "{name}: {:?} {}x{} 比{}:{} 補正後{}x{} 注意{:?} コメント「{comment}」",
                    ids,
                    d.image.width(),
                    d.image.height(),
                    d.aspect.x,
                    d.aspect.y,
                    cw,
                    ch,
                    d.warnings
                );
                let mut file = std::fs::File::create(Path::new(&out).join(format!("{name}.png"))).unwrap();
                save(&d.image, SaveFormat::Png, &mut file).unwrap();
            }
            Err(e) => println!("{name}: {:?} 失敗: {e}", ids),
        }
    }
}
