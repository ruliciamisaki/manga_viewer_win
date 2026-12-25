//! 試験用プラグイン（rgv-susie-testplugin）を補助プログラム経由で読む。
//! 先に `cargo build -p rgv-susie-testplugin`（32bit は `--target i686-pc-windows-msvc` も）が要る。
//! 無ければ飛ばす。
#![cfg(all(windows, target_pointer_width = "64"))]

use std::path::{Path, PathBuf};

use rgv_susie::{Bits, Host};

fn roundtrip(bits: Bits, helper: &Path, dll: &Path, ext: &str) {
    if !helper.is_file() || !dll.is_file() {
        eprintln!("補助プログラムか試験用プラグインが無いので飛ばします: {}", dll.display());
        return;
    }
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("susie-roundtrip-{ext}"));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::copy(dll, dir.join(format!("test.{ext}"))).unwrap();

    let host = match bits {
        Bits::X86 => Host::with_helpers(Some(helper.into()), None),
        Bits::X64 => Host::with_helpers(None, Some(helper.into())),
    };
    let entries = host.scan(&dir);
    assert_eq!(entries.len(), 1);
    let e = &entries[0];
    assert_eq!(e.bits, Some(bits));
    let info = e.info.as_ref().unwrap();
    assert_eq!(info.api, "00IN");
    assert_eq!(info.extensions(), ["tst"]);

    // 3x2: 赤 緑 青 / 白 黒 灰
    let mut data = b"TST1".to_vec();
    data.extend_from_slice(&3u16.to_le_bytes());
    data.extend_from_slice(&2u16.to_le_bytes());
    data.extend_from_slice(&[255, 0, 0, 0, 255, 0, 0, 0, 255, 255, 255, 255, 0, 0, 0, 128, 128, 128]);
    let img = host.decode(e, "a.tst", &data).unwrap().unwrap();
    assert_eq!((img.width(), img.height()), (3, 2));
    assert_eq!(img.get(0, 0), [255, 0, 0, 255]);
    assert_eq!(img.get(2, 0), [0, 0, 255, 255]);
    assert_eq!(img.get(2, 1), [128, 128, 128, 255]);

    // 違う中身は「読めない」
    assert!(host.decode(e, "b.tst", b"NOPE....").unwrap().is_none());
    // 続けて使える（補助プログラムが生きている）
    assert!(host.decode(e, "a.tst", &data).unwrap().is_some());
}

#[test]
fn sph_through_64bit_helper() {
    let helper = PathBuf::from(env!("CARGO_BIN_EXE_rgv-susie"));
    let dll = helper.with_file_name("rgv_susie_testplugin.dll");
    roundtrip(Bits::X64, &helper, &dll, "sph");
}

#[test]
fn spi_through_32bit_helper() {
    // target/debug/rgv-susie.exe → target/i686-pc-windows-msvc/debug/
    let helper64 = PathBuf::from(env!("CARGO_BIN_EXE_rgv-susie"));
    let profile = helper64.parent().unwrap();
    let dir = profile.parent().unwrap().join("i686-pc-windows-msvc").join(profile.file_name().unwrap());
    roundtrip(Bits::X86, &dir.join("rgv-susie.exe"), &dir.join("rgv_susie_testplugin.dll"), "spi");
}
