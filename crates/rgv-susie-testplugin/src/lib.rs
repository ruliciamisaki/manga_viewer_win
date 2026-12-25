//! 試験用の Susie プラグイン。補助プログラムとの往復を確かめるためだけのもの。
//!
//! 形式 "*.tst": "TST1" + 幅(u16 LE) + 高さ(u16 LE) + 上から下へ RGB 24bit。
//! DIB は下から上・BGR・4 バイト境界で返す（本物のプラグインと同じ）。
#![cfg(windows)]
#![allow(clippy::missing_safety_doc)]

use std::ffi::c_void;

type Handle = *mut c_void;

#[link(name = "kernel32")]
unsafe extern "system" {
    fn LocalAlloc(flags: u32, bytes: usize) -> Handle;
    fn LocalLock(mem: Handle) -> *mut c_void;
    fn LocalUnlock(mem: Handle) -> i32;
}

const INFO: [&[u8]; 4] = [b"00IN\0", b"Susie test plugin\0", b"*.tst\0", b"TST test image\0"];

#[unsafe(no_mangle)]
pub unsafe extern "system" fn GetPluginInfo(no: i32, buf: *mut u8, len: i32) -> i32 {
    let Some(s) = usize::try_from(no).ok().and_then(|i| INFO.get(i)) else { return 0 };
    let n = s.len().min(len.max(0) as usize);
    unsafe { std::ptr::copy_nonoverlapping(s.as_ptr(), buf, n) };
    (n as i32 - 1).max(0)
}

#[unsafe(no_mangle)]
pub unsafe extern "system" fn IsSupported(_name: *const u8, dw: usize) -> i32 {
    let head = unsafe { std::slice::from_raw_parts(dw as *const u8, 4) };
    (head == b"TST1") as i32
}

type Progress = unsafe extern "system" fn(i32, i32, isize) -> i32;

#[unsafe(no_mangle)]
pub unsafe extern "system" fn GetPicture(
    buf: *const u8,
    len: isize,
    flag: u32,
    pinfo: *mut Handle,
    pbits: *mut Handle,
    _progress: Progress,
    _ldata: isize,
) -> i32 {
    if flag & 7 != 1 || len < 8 {
        return 2; // 未対応
    }
    let data = unsafe { std::slice::from_raw_parts(buf, len as usize) };
    if &data[..4] != b"TST1" {
        return 2;
    }
    let w = u16::from_le_bytes([data[4], data[5]]) as usize;
    let h = u16::from_le_bytes([data[6], data[7]]) as usize;
    let px = &data[8..];
    if px.len() < w * h * 3 {
        return 4; // データ不足
    }
    let stride = (w * 3).div_ceil(4) * 4;
    unsafe {
        let hi = LocalAlloc(0x42, 40); // LHND
        let hb = LocalAlloc(0x42, stride * h);
        let info = LocalLock(hi) as *mut u8;
        let mut hdr = [0u8; 40];
        hdr[0..4].copy_from_slice(&40u32.to_le_bytes());
        hdr[4..8].copy_from_slice(&(w as i32).to_le_bytes());
        hdr[8..12].copy_from_slice(&(h as i32).to_le_bytes());
        hdr[12..14].copy_from_slice(&1u16.to_le_bytes());
        hdr[14..16].copy_from_slice(&24u16.to_le_bytes());
        std::ptr::copy_nonoverlapping(hdr.as_ptr(), info, 40);
        let bits = std::slice::from_raw_parts_mut(LocalLock(hb) as *mut u8, stride * h);
        for y in 0..h {
            let row = &mut bits[(h - 1 - y) * stride..];
            for x in 0..w {
                let s = &px[(y * w + x) * 3..];
                row[x * 3] = s[2];
                row[x * 3 + 1] = s[1];
                row[x * 3 + 2] = s[0];
            }
        }
        LocalUnlock(hi);
        LocalUnlock(hb);
        *pinfo = hi;
        *pbits = hb;
    }
    0
}
