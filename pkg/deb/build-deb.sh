#!/bin/bash
set -euo pipefail

cd "$(dirname "$0")/../.."
[ "${ZESTFILES_INNER:-}" = 1 ] || exec pkg/container.sh deb "${1:-debian:12}" pkg/deb/build-deb.sh

VERSION=$(grep '^version' Cargo.toml | head -1 | sed 's/.*"\(.*\)".*/\1/; s/-/~/')
ARCH=$(dpkg --print-architecture)
FULL="$VERSION-$SUFFIX"
WORK=$(mktemp -d)
trap 'rm -rf "$WORK"' EXIT
TREE="$WORK/zestfiles"
OUT="$PWD/target/packages"

cargo build --release --locked
mkdir -p "$TREE/DEBIAN" "$WORK/debian" "$OUT"
pkg/stage.sh "$TREE/usr" "$CARGO_TARGET_DIR/release"
install -Dm644 LICENSE "$TREE/usr/share/doc/zestfiles/copyright"
{ echo; cat assets/symbols/LICENSE; } >> "$TREE/usr/share/doc/zestfiles/copyright"

printf 'Source: zestfiles\n\nPackage: zestfiles\nArchitecture: any\n' > "$WORK/debian/control"
LIBRARIES=$(cd "$WORK" && dpkg-shlibdeps -O "$TREE/usr/bin/zestfiles" | sed -n 's/^shlibs:Depends=//p')
WINDOW="libwayland-client0, libwayland-egl1, libxkbcommon0, libegl1, libvulkan1, mesa-vulkan-drivers | libgl1-mesa-dri"
cat > "$TREE/DEBIAN/control" <<CONTROL
Package: zestfiles
Version: $FULL
Section: utils
Priority: optional
Architecture: $ARCH
Depends: $LIBRARIES, $WINDOW, hicolor-icon-theme
Recommends: curl, gvfs-backends, gvfs-fuse, libarchive-tools, libglib2.0-bin, librsvg2-bin, p7zip-full | 7zip, pkexec | policykit-1, poppler-utils, udisks2, xdg-utils
Suggests: avahi-utils, eject, ffmpeg, git, plocate, unrar, xdg-desktop-portal
Installed-Size: $(du -sk "$TREE" | cut -f1)
Maintainer: lemonxah <1177450+lemonxah@users.noreply.github.com>
Homepage: https://github.com/lemonxah/zestfiles
Description: File browser for Wayland desktops
 Shows folders, archives, drives and network addresses in tabs and split
 views. It can also show the file dialogs of other programs.
CONTROL

dpkg-deb --build --root-owner-group "$TREE" "$OUT/zestfiles_${FULL}_$ARCH.deb"
