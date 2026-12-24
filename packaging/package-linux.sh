#!/usr/bin/env bash
# Makes the Linux copy of Disc Harbor (run on Linux, or by the GitHub build):
#   dist/disc-harbor-<version>-linux-x86_64.tar.gz
# holding the program, its icon and menu entry, install.sh / uninstall.sh,
# the USB permission rules for MiniDisc recorders, Read me and licences.
# Needs: Rust, a C compiler, pkg-config and the ALSA headers, plus cmake and
# libsndfile for the atracdenc encoder (LP2/LP4/ATRAC3plus) that goes along
# (Debian/Ubuntu: sudo apt install build-essential pkg-config libasound2-dev
#  cmake libsndfile1-dev).
# The Hi-MD writer (disc-harbor-himd, GPL-2.0-only, a separate program that
# Disc Harbor runs) goes alongside; see LICENSES.md.
set -euo pipefail
app="$(cd "$(dirname "$0")/.." && pwd)"
cd "$app"

version="$(sed -n 's/^version *= *"\([^"]*\)".*/\1/p' Cargo.toml | head -n 1)"
arch="$(uname -m)"
echo "Building Disc Harbor $version for Linux ($arch)..."
cargo build --release --locked --workspace

name="disc-harbor-$version-linux-$arch"
out="dist/$name"
rm -rf "$out" "dist/$name.tar.gz"
mkdir -p "$out/licences/atracdenc" "$out/licences/hi-md-writer"

cp target/release/disc-harbor "$out/disc-harbor"
cp target/release/disc-harbor-himd "$out/disc-harbor-himd"

# atracdenc (LGPL-2.1), built from its author's release; its source goes on
# the release page next to the downloads. "-include cstdint" lets version
# 0.2.3 build with newer compilers.
atracdenc_version=0.2.3
work="target/atracdenc-build"
mkdir -p "$work"
if [ ! -x "$work/build/atracdenc" ]; then
    curl -fsSL -o "$work/src.tar.xz" "https://github.com/dcherednik/atracdenc/releases/download/$atracdenc_version/atracdenc-$atracdenc_version.tar.xz"
    tar -C "$work" -xf "$work/src.tar.xz"
    cmake -S "$work/atracdenc-$atracdenc_version/src" -B "$work/build" -DCMAKE_BUILD_TYPE=Release -DCMAKE_CXX_FLAGS="-include cstdint"
    cmake --build "$work/build" -j "$(nproc)" --target atracdenc
fi
cp "$work/build/atracdenc" "$out/atracdenc"
strip "$out/disc-harbor" "$out/disc-harbor-himd" "$out/atracdenc" 2>/dev/null || true
target/release/disc-harbor --export-icon "$out/.icon"
mv "$out/.icon/disc-harbor.png" "$out/disc-harbor.png"
rm -rf "$out/.icon"
cp packaging/linux/disc-harbor.desktop packaging/linux/install.sh packaging/linux/uninstall.sh "$out/"
cp packaging/60-disc-harbor.rules "$out/"
cp "packaging/linux/Read me.txt" "$out/"
chmod +x "$out/disc-harbor" "$out/disc-harbor-himd" "$out/atracdenc" "$out/install.sh" "$out/uninstall.sh"
cp LICENSE "$out/licences/Disc Harbor - GPL-3.0.txt"
cp licenses/THIRD-PARTY-LICENSES.txt "$out/licences/"
cp third_party/atracdenc/LICENSE third_party/atracdenc/NOTICE.txt "$out/licences/atracdenc/"
cp himd-writer/LICENSE "$out/licences/hi-md-writer/disc-harbor-himd - GPL-2.0.txt"
cp himd-writer/NOTICE.txt "$out/licences/hi-md-writer/"

tar -C dist -czf "dist/$name.tar.gz" "$name"
echo
echo "Done: dist/$name.tar.gz"
