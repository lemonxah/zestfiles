#!/bin/bash
set -euo pipefail

cd "$(dirname "$0")/.."
pkg/appimage/build-appimage.sh
pkg/deb/build-deb.sh debian:12
pkg/deb/build-deb.sh debian:13
pkg/rpm/build-rpm.sh
command ls -lh target/packages
