#!/bin/sh
# Builds dist/HexaMusic-VERSION-linux-x64.tar.gz and .deb. Needs Rust, a C compiler,
# python3, pkg-config and the ALSA headers (Debian and Ubuntu: libasound2-dev).
set -eu
cd "$(dirname "$0")/../.."
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
case $(uname -m) in x86_64) arch=x64 deb=amd64 ;; aarch64) arch=arm64 deb=arm64 ;; *) arch=$(uname -m) deb=$arch ;; esac
cargo build --release
bin="${CARGO_TARGET_DIR:-target}/release/hexamusic"
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
mkdir -p dist

dir="$work/HexaMusic-$version"
mkdir "$dir"
install -m755 "$bin" "$dir/hexamusic"
install -m644 platform/linux/hexamusic.desktop README.md "$dir"
python3 platform/web/icon.py "$dir/hexamusic.png" 256
tar -C "$work" --owner=0 --group=0 -czf "dist/HexaMusic-$version-linux-$arch.tar.gz" "HexaMusic-$version"

root="$work/deb"
install -Dm755 "$bin" "$root/usr/bin/hexamusic"
install -Dm644 platform/linux/hexamusic.desktop "$root/usr/share/applications/hexamusic.desktop"
install -Dm644 "$dir/hexamusic.png" "$root/usr/share/icons/hicolor/256x256/apps/hexamusic.png"
mkdir "$root/DEBIAN"
cat > "$root/DEBIAN/control" <<END
Package: hexamusic
Version: $version
Architecture: $deb
Maintainer: HexaPro521 <224296389+HexaPro521@users.noreply.github.com>
Section: sound
Priority: optional
Installed-Size: $(du -sk "$root/usr" | cut -f1)
Depends: libc6 (>= $(objdump -T "$bin" | sed -n 's/.*GLIBC_\([0-9.]*\).*/\1/p' | sort -V | tail -1)), libgcc-s1, libasound2t64 | libasound2, libxkbcommon0, libxkbcommon-x11-0, libx11-6, libx11-xcb1, libxcursor1, libxi6
Recommends: mesa-vulkan-drivers | libgl1, xdg-desktop-portal
Description: Multitrack music editor
 Record, edit and mix audio and MIDI, with built-in instruments and effects.
END
chmod -R go-w "$root"
dpkg-deb --build --root-owner-group "$root" "dist/HexaMusic-$version-linux-$arch.deb"
ls -l dist
