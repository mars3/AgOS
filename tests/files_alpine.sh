#!/bin/bash
# Файловый менеджер собирается на той же Alpine, что и образ, и проверяется на экране без монитора.
# Готовая программа остаётся в .packages, её же возьмёт сборка образа. Нужен Docker.
set -euo pipefail
cd "$(dirname "$0")/.."
CACHE=${AGOS_FILES_CACHE:-$PWD/.build/files}
READY=".packages/rustyfiles-$(files/fetch.sh --id)"
mkdir -p "$CACHE/cargo" "$CACHE/target" "$CACHE/shots" .packages
run() {
	docker run --rm -i -v "$CACHE:/cache" -v "$PWD:/agos" -w /agos \
		-e CARGO_HOME=/cache/cargo -e CARGO_TARGET_DIR=/cache/target alpine:3.25.1 sh -eu
}
if [ ! -d "$READY" ]; then
	files/fetch.sh "$CACHE/src"
	run <<IN
files/build /cache/src /cache/ready
mv /cache/ready $READY
IN
fi
run <<IN
apk add --no-cache -q labwc grim wtype procps-ng mesa-vulkan-swrast vulkan-loader fontconfig freetype libxkbcommon libxkbcommon-x11 libxcb alsa-lib shared-mime-info xkeyboard-config
files/install $READY /
mkdir -p /usr/share/fonts/inter
cp shell/fonts/*.ttf /usr/share/fonts/inter/
ls -l /usr/libexec/agos/rustyfiles
ldd /usr/libexec/agos/rustyfiles
tests/files_ui.sh /cache/shots
IN
