#!/bin/bash
set -euo pipefail

cd "$(dirname "$0")/.."
[ $# -gt 0 ] || { echo "usage: pkg/try.sh IMAGE..." >&2; exit 1; }
ENGINE=$(command -v podman || command -v docker || true)
[ -n "$ENGINE" ] || { echo "podman or docker is required" >&2; exit 1; }
VERSION=$(grep '^version' Cargo.toml | head -1 | sed 's/.*"\(.*\)".*/\1/')

inside() {
    set -Eeuo pipefail
    trap 'echo "FAILED on $IMAGE: $BASH_COMMAND" >&2' ERR
    export DEBIAN_FRONTEND=noninteractive
    installed() {
        desktop=/usr/share/applications/zestfiles.desktop
        [ -s "$desktop" ]
        [ -s /usr/share/icons/hicolor/scalable/apps/zestfiles.svg ]
        [ -s /usr/share/xdg-desktop-portal/portals/zestfiles.portal ]
        grep -qx 'Exec=/usr/bin/zestfiles --portal' /usr/share/dbus-1/services/org.freedesktop.impl.portal.desktop.zestfiles.service
        grep -qx 'Exec=/usr/bin/zestfiles --service' /usr/share/dbus-1/services/zestfiles.FileManager1.service
        starts zestfiles
    }
    starts() {
        [ "$("$@" --version)" = "zestfiles $EXPECTED" ]
        echo "OK $1 on $IMAGE"
    }
    . /etc/os-release
    shopt -s nullglob
    tried=
    release="$ID${VERSION_ID%%.*}"
    if [ "$ID" = ubuntu ]; then
        [ "${VERSION_ID%%.*}" -ge 24 ] && release=debian13 || release=debian12
    fi
    deb=(/packages/*"-${release}"_*.deb)
    if [ "$ID" != fedora ] && [ ${#deb[@]} -gt 0 ]; then
        apt-get update -qq
        apt-get install -y -qq --no-install-recommends "${deb[0]}" >/dev/null 2>&1
        installed
        tried=1
    fi
    rpm=(/packages/*.rpm)
    if [ "$ID" = fedora ] && [ ${#rpm[@]} -gt 0 ]; then
        dnf install -y -q --setopt=install_weak_deps=False "${rpm[0]}" >/dev/null
        installed
        tried=1
    fi
    image=(/packages/*.AppImage)
    if [ ${#image[@]} -gt 0 ]; then
        cp "${image[0]}" /tmp/zestfiles.AppImage
        chmod +x /tmp/zestfiles.AppImage
        starts /tmp/zestfiles.AppImage --appimage-extract-and-run
        tried=1
    fi
    tarball=(/packages/*.tar.xz)
    if [ ${#tarball[@]} -gt 0 ]; then
        command -v xz >/dev/null || { apt-get update -qq && apt-get install -y -qq xz-utils >/dev/null 2>&1; }
        export HOME=/tmp/home
        mkdir -p "$HOME" /tmp/tree
        tar -xJf "${tarball[0]}" -C /tmp/tree
        /tmp/tree/*/install.sh
        grep -q "^Exec=$HOME/.local/bin/zestfiles %U" "$HOME/.local/share/applications/zestfiles.desktop"
        services="$HOME/.local/share/dbus-1/services"
        grep -qx "Exec=$HOME/.local/bin/zestfiles --portal" "$services/org.freedesktop.impl.portal.desktop.zestfiles.service"
        grep -qx "Exec=$HOME/.local/bin/zestfiles --service" "$services/zestfiles.FileManager1.service"
        [ -s "$HOME/.local/share/xdg-desktop-portal/portals/zestfiles.portal" ]
        starts "$HOME/.local/bin/zestfiles"
        tried=1
    fi
    [ -n "$tried" ] || { echo "no package for $IMAGE in target/packages" >&2; exit 1; }
}

for image in "$@"; do
    "$ENGINE" run --rm -v "$PWD/target/packages:/packages:ro,Z" -e "IMAGE=$image" -e "EXPECTED=$VERSION" \
        "$image" bash -c "$(declare -f inside); inside"
done
