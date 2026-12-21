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

identity="${MACOS_SIGN_IDENTITY:--}"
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
