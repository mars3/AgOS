#!/bin/bash
# Файловый менеджер собирается на той же Alpine, что и образ. Нужен Docker.
set -euo pipefail
cd "$(dirname "$0")/.."
CACHE=${AGOS_FILES_CACHE:-$PWD/.build/files}
mkdir -p "$CACHE/cargo" "$CACHE/target"
files/fetch.sh "$CACHE/src"
docker run --rm -i -v "$CACHE:/cache" -v "$PWD:/agos:ro" \
	-e CARGO_HOME=/cache/cargo -e CARGO_TARGET_DIR=/cache/target alpine:3.25.1 sh -eu <<'IN'
apk update -q
for p in mesa-vulkan-swrast mesa-vulkan-intel mesa-vulkan-ati mesa-vulkan-nouveau mesa-vulkan-virtio udisks2 polkit polkit-noelogind ntfs-3g exfatprogs shared-mime-info xdg-user-dirs; do apk search -x "$p"; done
apk info -s mesa-vulkan-swrast mesa-vulkan-intel mesa-vulkan-ati mesa-vulkan-nouveau udisks2 polkit-noelogind 2>/dev/null
apk add --no-cache -q cargo git pkgconf clang lld fontconfig-dev freetype-dev libxkbcommon-dev wayland-dev libxcb-dev alsa-lib-dev
cargo --version
cd /cache/src
cargo build --release --locked -p rf-app --bin rustyfiles 2>&1 | tail -n 60
ls -l /cache/target/release/rustyfiles
ldd /cache/target/release/rustyfiles
IN
