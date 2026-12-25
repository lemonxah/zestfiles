#!/bin/bash
set -euo pipefail

cd "$(dirname "$0")"
BIN="$HOME/.local/bin"
SHARE="${XDG_DATA_HOME:-$HOME/.local/share}"

install -Dm755 bin/zestfiles "$BIN/zestfiles"
while IFS= read -r -d '' file; do
    install -Dm644 "$file" "$SHARE/${file#share/}"
done < <(find share -type f -print0)
sed -i "s|Exec=zestfiles|Exec=$BIN/zestfiles|" "$SHARE/applications/zestfiles.desktop"
sed -i "s|^Exec=[^ ]*|Exec=$BIN/zestfiles|" \
    "$SHARE/dbus-1/services/org.freedesktop.impl.portal.desktop.zestfiles.service" \
    "$SHARE/dbus-1/services/zestfiles.FileManager1.service"

echo "The program is $BIN/zestfiles"
