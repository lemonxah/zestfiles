#!/bin/bash
set -euo pipefail

cd "$(dirname "$0")/../.."
[ "${ZESTFILES_INNER:-}" = 1 ] || exec pkg/container.sh rpm "${1:-fedora:latest}" pkg/rpm/build-rpm.sh

VERSION=$(grep '^version' Cargo.toml | head -1 | sed 's/.*"\(.*\)".*/\1/; s/-/~/')
TOP="$CARGO_TARGET_DIR/rpmbuild"
OUT="$PWD/target/packages"
rm -rf "$TOP"
mkdir -p "$TOP"/{BUILD,RPMS,SOURCES,SPECS,SRPMS} "$OUT"
tar -czf "$TOP/SOURCES/zestfiles-$VERSION.tar.gz" \
    --exclude-vcs --exclude=./target --exclude=./pkg/deb/ppa \
    --transform "s,^\.,zestfiles-$VERSION," .
cp pkg/rpm/zestfiles.spec "$TOP/SPECS/"
rpmbuild --define "_topdir $TOP" --define "cargo_target $CARGO_TARGET_DIR" -bb "$TOP/SPECS/zestfiles.spec"
find "$TOP/RPMS" -name '*.rpm' -exec cp -t "$OUT" {} +
