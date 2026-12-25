#!/bin/bash
set -euo pipefail

USAGE="usage: pkg/stage.sh DESTINATION [RELEASE_DIR] [PREFIX]"
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
DEST="${1:?$USAGE}"
BUILD="${2:-$ROOT/target/release}"
PREFIX="${3:-/usr}"

service() {
    install -Dm644 "$ROOT/data/$1" "$DEST/share/$2"
    sed -i "s|@program@|$PREFIX/bin/zestfiles|" "$DEST/share/$2"
}

install -Dm755 "$BUILD/zestfiles" "$DEST/bin/zestfiles"
install -Dm644 "$ROOT/data/zestfiles.desktop" "$DEST/share/applications/zestfiles.desktop"
install -Dm644 "$ROOT/data/icons/zestfiles.svg" "$DEST/share/icons/hicolor/scalable/apps/zestfiles.svg"
install -Dm644 "$ROOT/data/completions/zestfiles.bash" "$DEST/share/bash-completion/completions/zestfiles"
install -Dm644 "$ROOT/data/completions/zestfiles.fish" "$DEST/share/fish/vendor_completions.d/zestfiles.fish"
install -Dm644 "$ROOT/data/completions/zestfiles.zsh" "$DEST/share/zestfiles/zestfiles.zsh"
install -Dm644 "$ROOT/data/zestfiles.portal" "$DEST/share/xdg-desktop-portal/portals/zestfiles.portal"
service org.freedesktop.impl.portal.desktop.zestfiles.service \
    dbus-1/services/org.freedesktop.impl.portal.desktop.zestfiles.service
service org.freedesktop.FileManager1.service dbus-1/services/zestfiles.FileManager1.service
