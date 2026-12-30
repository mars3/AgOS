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
install -D -m 0644 -t "$TOOL/agent/src" agent/src/wire.rs agent/src/rules.rs agent/src/local.rs agent/src/learn.rs agent/src/tier.rs
# Стол агента сверяет, кто пришёл, той же проверкой, что и службы.
install -D -m 0644 voice/src/peer.rs "$TOOL/voice/src/peer.rs"
install -D -m 0644 control/src/crash.rs "$TOOL/control/src/crash.rs"
install -D -m 0644 -t "$TOOL/cloud/src" cloud/src/wire.rs cloud/src/vendors.rs
tool_sh "cd /shell && CARGO_HOME=/shell/cargo cargo build --release --locked"
