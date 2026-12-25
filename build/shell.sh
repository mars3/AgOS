#!/bin/bash
# Собирает экран AgOS внутри корня сборки, то есть под musl этой же Alpine.
set -euo pipefail

AGOS_ROOT=$(cd "$(dirname "$0")/.." && pwd)
cd "$AGOS_ROOT"
# shellcheck source=build/common.sh
. build/common.sh

TOOL="$AGOS_ROOT/.build/alpine"
tool_sh "apk add --no-cache cargo pkgconf libxkbcommon-dev wayland-dev"
mkdir -p "$TOOL/shell"
rm -rf "$TOOL/shell/src" "$TOOL/shell/fonts" "$TOOL/style"
cp -r shell/Cargo.toml shell/Cargo.lock shell/src shell/fonts "$TOOL/shell/"
# Значки встраиваются в программу.
cp -r style "$TOOL/style"
# Протокол ИИ-службы у экрана и службы один.
install -D -m 0644 agent/src/wire.rs "$TOOL/agent/src/wire.rs"
install -D -m 0644 -t "$TOOL/cloud/src" cloud/src/wire.rs cloud/src/vendors.rs
tool_sh "cd /shell && CARGO_HOME=/shell/cargo cargo build --release --locked"
