#!/usr/bin/env bash
# Makes the Mac copy of Disc Harbor (run on a Mac, or by the GitHub build):
#   dist/DiscHarbor-<version>-macos.dmg
# holding "Disc Harbor.app", one program for both Apple-silicon and Intel
# Macs. Needs Rust (rustup) and Xcode's command line tools.
#
# The app is signed "ad hoc" (no Apple developer account), so the first
# time it's opened macOS asks: right-click the app > Open > Open. To sign
# and notarise it properly, set MACOS_SIGN_IDENTITY to a "Developer ID
# Application" certificate's name before running this.
set -euo pipefail
app="$(cd "$(dirname "$0")/.." && pwd)"
cd "$app"

version="$(sed -n 's/^version *= *"\([^"]*\)".*/\1/p' Cargo.toml | head -n 1)"
echo "Building Disc Harbor $version for macOS (Apple silicon and Intel)..."
rustup target add aarch64-apple-darwin x86_64-apple-darwin
export MACOSX_DEPLOYMENT_TARGET=11.0
cargo build --release --locked --workspace --target aarch64-apple-darwin
cargo build --release --locked --workspace --target x86_64-apple-darwin

bundle="dist/macos/Disc Harbor.app"
rm -rf dist/macos "dist/DiscHarbor-$version-macos.dmg"
mkdir -p "$bundle/Contents/MacOS" "$bundle/Contents/Resources"
# The app, and next to it the Hi-MD writer (a separate GPL-2.0-only program
# the app runs; see LICENSES.md).
for prog in disc-harbor disc-harbor-himd; do
    lipo -create -output "$bundle/Contents/MacOS/$prog" \
        "target/aarch64-apple-darwin/release/$prog" \
        "target/x86_64-apple-darwin/release/$prog"
done

# The atracdenc encoder (LGPL-2.1) for LP2 and LP4, built from its author's
# release with libsndfile (LGPL-2.1, for reading WAV files) built in, so
# nothing else needs installing. One build per kind of Mac, joined into one
# program like the app. Both sources go on the release page.
atracdenc_version=0.2.3
sndfile_version=1.2.2
work="target/atracdenc-macos"
if [ ! -x "$work/atracdenc" ]; then
    rm -rf "$work"
    mkdir -p "$work"
    curl -fsSL -o "$work/atracdenc.tar.xz" "https://github.com/dcherednik/atracdenc/releases/download/$atracdenc_version/atracdenc-$atracdenc_version.tar.xz"
    curl -fsSL -o "$work/sndfile.tar.xz" "https://github.com/libsndfile/libsndfile/releases/download/$sndfile_version/libsndfile-$sndfile_version.tar.xz"
    tar -xf "$work/atracdenc.tar.xz" -C "$work"
    tar -xf "$work/sndfile.tar.xz" -C "$work"
    for arch in arm64 x86_64; do
        prefix="$PWD/$work/sndfile-$arch"
        cmake -S "$work/libsndfile-$sndfile_version" -B "$work/build-sndfile-$arch" \
            -DCMAKE_BUILD_TYPE=Release -DCMAKE_POLICY_VERSION_MINIMUM=3.5 -DCMAKE_OSX_ARCHITECTURES="$arch" -DCMAKE_INSTALL_PREFIX="$prefix" \
            -DBUILD_SHARED_LIBS=OFF -DBUILD_PROGRAMS=OFF -DBUILD_EXAMPLES=OFF -DBUILD_TESTING=OFF \
            -DENABLE_EXTERNAL_LIBS=OFF -DENABLE_MPEG=OFF -DENABLE_CPACK=OFF -DENABLE_PACKAGE_CONFIG=OFF \
            -DINSTALL_PKGCONFIG_MODULE=OFF -DINSTALL_MANPAGES=OFF
        cmake --build "$work/build-sndfile-$arch" -j "$(sysctl -n hw.ncpu)"
        cmake --install "$work/build-sndfile-$arch"
        cmake -S "$work/atracdenc-$atracdenc_version/src" -B "$work/build-atracdenc-$arch" \
            -DCMAKE_BUILD_TYPE=Release -DCMAKE_POLICY_VERSION_MINIMUM=3.5 -DCMAKE_OSX_ARCHITECTURES="$arch" -DCMAKE_CXX_FLAGS="-include cstdint" \
            -DLIBSNDFILE_INCLUDE_DIR="$prefix/include" -DSNDFILE_LIBRARY="$prefix/lib/libsndfile.a"
        cmake --build "$work/build-atracdenc-$arch" -j "$(sysctl -n hw.ncpu)" --target atracdenc
    done
    lipo -create -output "$work/atracdenc" "$work/build-atracdenc-arm64/atracdenc" "$work/build-atracdenc-x86_64/atracdenc"
    cp "$work/libsndfile-$sndfile_version/COPYING" "$work/libsndfile-COPYING.txt"
fi
cp "$work/atracdenc" "$bundle/Contents/MacOS/atracdenc"
strip -x "$bundle/Contents/MacOS/atracdenc" 2>/dev/null || true
lipo -info "$bundle/Contents/MacOS/atracdenc"
# It must stand on its own: only macOS's own libraries.
if otool -L "$bundle/Contents/MacOS/atracdenc" | grep -E '^[[:space:]]' | grep -v -E '^[[:space:]]*/(usr/lib|System)/'; then
    echo "atracdenc needs libraries that don't come with macOS" >&2
    exit 1
fi
# A quick try: one second of silence encoded to LP2 and LP4.
tone="$work/try.wav"
python3 - "$tone" <<'EOF'
import sys, wave
with wave.open(sys.argv[1], "wb") as w:
    w.setnchannels(2); w.setsampwidth(2); w.setframerate(44100)
    w.writeframes(b"\0" * 44100 * 4)
EOF
for codec in atrac3 atrac3_lp4; do
    rm -f "$work/try.oma"
    "$bundle/Contents/MacOS/atracdenc" -e "$codec" -i "$tone" -o "$work/try.oma" > /dev/null
    test -s "$work/try.oma" || { echo "atracdenc didn't encode $codec" >&2; exit 1; }
    if arch -x86_64 /usr/bin/true 2>/dev/null; then
        rm -f "$work/try.oma"
        arch -x86_64 "$bundle/Contents/MacOS/atracdenc" -e "$codec" -i "$tone" -o "$work/try.oma" > /dev/null
        test -s "$work/try.oma" || { echo "atracdenc (Intel) didn't encode $codec" >&2; exit 1; }
    fi
done
echo "atracdenc works."

# The icon, drawn by the app itself.
"$bundle/Contents/MacOS/disc-harbor" --export-icon dist/macos/icon
iconutil -c icns -o "$bundle/Contents/Resources/AppIcon.icns" dist/macos/icon/DiscHarbor.iconset
rm -rf dist/macos/icon

sed "s/@VERSION@/$version/g" packaging/macos/Info.plist > "$bundle/Contents/Info.plist"
printf 'APPL????' > "$bundle/Contents/PkgInfo"
mkdir -p "$bundle/Contents/Resources/Licences"
cp LICENSE "$bundle/Contents/Resources/Licences/Disc Harbor - GPL-3.0.txt"
cp licenses/THIRD-PARTY-LICENSES.txt "$bundle/Contents/Resources/Licences/"
mkdir -p "$bundle/Contents/Resources/Licences/Hi-MD writer"
cp himd-writer/LICENSE "$bundle/Contents/Resources/Licences/Hi-MD writer/disc-harbor-himd - GPL-2.0.txt"
cp himd-writer/NOTICE.txt "$bundle/Contents/Resources/Licences/Hi-MD writer/"
mkdir -p "$bundle/Contents/Resources/Licences/atracdenc"
cp third_party/atracdenc/LICENSE third_party/atracdenc/NOTICE.txt "$bundle/Contents/Resources/Licences/atracdenc/"
cp "$work/libsndfile-COPYING.txt" "$bundle/Contents/Resources/Licences/atracdenc/libsndfile - LGPL-2.1.txt"

identity="${MACOS_SIGN_IDENTITY:--}"
# The helper programs first, then the app around them.
for prog in atracdenc disc-harbor-himd; do
    codesign --force --options runtime --sign "$identity" "$bundle/Contents/MacOS/$prog"
done
codesign --force --deep --options runtime --entitlements packaging/macos/entitlements.plist --sign "$identity" "$bundle"
codesign --verify --verbose "$bundle"

# The disk image: the app, a shortcut to Applications to drag it onto, and the Read me.
stage="dist/macos/stage"
mkdir -p "$stage"
cp -R "$bundle" "$stage/"
ln -s /Applications "$stage/Applications"
cp "packaging/macos/Read me.txt" "$stage/"
hdiutil create -volname "Disc Harbor $version" -srcfolder "$stage" -ov -format UDZO "dist/DiscHarbor-$version-macos.dmg"
rm -rf "$stage"
echo
echo "Done: dist/DiscHarbor-$version-macos.dmg"
