#!/bin/sh
# Builds dist/HexaMusic-VERSION-macos.dmg for Apple and Intel processors. Needs Rust and
# Apple's command line tools (xcode-select --install). Only works on a Mac.
set -eu
cd "$(dirname "$0")/../.."
export MACOSX_DEPLOYMENT_TARGET=11.0
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
out="${CARGO_TARGET_DIR:-target}"
rustup target add aarch64-apple-darwin x86_64-apple-darwin
cargo build --release --target aarch64-apple-darwin --target x86_64-apple-darwin
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
mkdir -p dist

app="$work/disk/HexaMusic.app/Contents"
mkdir -p "$app/MacOS" "$app/Resources" "$work/HexaMusic.iconset"
lipo -create -output "$app/MacOS/hexamusic" "$out/aarch64-apple-darwin/release/hexamusic" "$out/x86_64-apple-darwin/release/hexamusic"
sed "s/VERSION/$version/" platform/macos/Info.plist > "$app/Info.plist"
for n in 16 32 128 256 512; do
    python3 platform/web/icon.py "$work/HexaMusic.iconset/icon_${n}x$n.png" $n 0.88
    python3 platform/web/icon.py "$work/HexaMusic.iconset/icon_${n}x$n@2x.png" $((n * 2)) 0.88
done
iconutil -c icns -o "$app/Resources/HexaMusic.icns" "$work/HexaMusic.iconset"
# Signed for nobody in particular: Apple processors refuse programs without any signature.
codesign --force --deep --sign - "$work/disk/HexaMusic.app"
codesign --verify --strict "$work/disk/HexaMusic.app"
ln -s /Applications "$work/disk/Applications"
hdiutil create -quiet -ov -volname HexaMusic -srcfolder "$work/disk" -format UDZO "dist/HexaMusic-$version-macos.dmg"
ls -l dist
