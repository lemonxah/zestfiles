#!/bin/bash
set -euo pipefail

STAGED="$(cd "${1:?usage: pkg/tarball/build-tarball.sh STAGED_DIR [VERSION]}" && pwd)"
cd "$(dirname "$0")/../.."
VERSION="${2:-$(grep '^version' Cargo.toml | head -1 | sed 's/.*"\(.*\)".*/\1/')}"
NAME="zestfiles-$VERSION-linux-$(uname -m)"
OUT="$PWD/target/packages"
WORK=$(mktemp -d)
trap 'rm -rf "$WORK"' EXIT
TREE="$WORK/$NAME"

mkdir -p "$TREE" "$OUT"
cp -a "$STAGED/bin" "$STAGED/share" "$TREE/"
install -m755 pkg/tarball/install.sh "$TREE/install.sh"
install -m644 LICENSE "$TREE/LICENSE"
install -m644 assets/symbols/LICENSE "$TREE/LICENSE.symbols"

tar -C "$WORK" --sort=name --owner=0 --group=0 --numeric-owner -cf - "$NAME" | xz -T0 -6 > "$OUT/$NAME.tar.xz"
echo "$OUT/$NAME.tar.xz"
