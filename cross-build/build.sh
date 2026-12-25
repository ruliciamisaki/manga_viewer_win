#!/bin/bash
# Linux から Windows 用の MangaViewer.exe を作る。
# 用意: apt install gcc-mingw-w64-x86-64 g++-mingw-w64-x86-64 / rustup target add x86_64-pc-windows-gnu
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
cd "$here/.."
target=x86_64-pc-windows-gnu
work=$PWD/target/cross
mkdir -p "$work"

export PATH="$here/bin:$PATH"
export CXXFLAGS_x86_64_pc_windows_gnu="-I$here/inc"

# unrar_sys は Linux 上では isnt.cpp を飛ばすので、自分で作って足す
cargo fetch --locked --target $target
unrar=$(cargo metadata --format-version 1 --locked | python3 -c '
import json, os, sys
print(next(os.path.dirname(p["manifest_path"]) for p in json.load(sys.stdin)["packages"] if p["name"] == "unrar_sys"))')
x86_64-w64-mingw32-g++ -O2 -DRARDLL -DUNRAR -DSILENT -I"$here/inc" -I"$unrar/vendor/unrar" -c "$unrar/vendor/unrar/isnt.cpp" -o "$work/isnt.o"

flags="-C link-arg=$work/isnt.o"
for a in -lpowrprof -lshell32 -Wl,-Bstatic -lstdc++ -lwinpthread -Wl,-Bdynamic -static-libgcc; do flags+=" -C link-arg=$a"; done
export CARGO_TARGET_X86_64_PC_WINDOWS_GNU_RUSTFLAGS="$flags"
cargo build --release --locked --target $target -p manga-viewer
echo "できました: target/$target/release/MangaViewer.exe"
