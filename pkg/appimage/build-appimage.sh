#!/bin/bash
set -euo pipefail

cd "$(dirname "$0")/../.."
[ "${ZESTFILES_INNER:-}" = 1 ] || exec pkg/container.sh appimage "${1:-ubuntu:22.04}" pkg/appimage/build-appimage.sh

VERSION=$(grep '^version' Cargo.toml | head -1 | sed 's/.*"\(.*\)".*/\1/')
APPDIR="$CARGO_TARGET_DIR/AppDir"
OUT="$PWD/target/packages"
NAME="zestfiles-$VERSION-x86_64.AppImage"

cargo build --release --locked
rm -rf "$APPDIR"
mkdir -p "$OUT"
pkg/stage.sh "$APPDIR/usr" "$CARGO_TARGET_DIR/release"
pkg/tarball/build-tarball.sh "$APPDIR/usr" "$VERSION"
rm -r "$APPDIR/usr/share/dbus-1" "$APPDIR/usr/share/xdg-desktop-portal" "$APPDIR/usr/share/zestfiles"

SYSTEM="/usr/lib/$(gcc -print-multiarch)"
for lib in libxkbcommon.so.0 libwayland-client.so.0 libwayland-egl.so.1; do
    install -Dm644 "$SYSTEM/$lib" "$APPDIR/usr/lib/fallback/$lib/$lib"
done
for package in libxkbcommon0 libwayland-client0 libwayland-egl1; do
    install -Dm644 "/usr/share/doc/$package/copyright" "$APPDIR/usr/share/doc/$package/copyright"
done

install -Dm644 LICENSE "$APPDIR/usr/share/doc/zestfiles/LICENSE"
install -Dm644 assets/symbols/LICENSE "$APPDIR/usr/share/doc/zestfiles/LICENSE.symbols"
install -m755 pkg/appimage/AppRun "$APPDIR/AppRun"
cp data/zestfiles.desktop data/icons/zestfiles.svg "$APPDIR/"
rsvg-convert --width 256 --height 256 --output "$APPDIR/.DirIcon" data/icons/zestfiles.svg

cd "$OUT"
rm -f "$NAME" "$NAME.zsync"
ARCH=x86_64 VERSION="$VERSION" appimagetool --runtime-file /opt/runtime-x86_64 "$APPDIR" "$NAME"
