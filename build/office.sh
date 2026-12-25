#!/bin/bash
# Офис в образе (ADR 0028): GenOffice закреплённого коммита с правками AgOS и Electron из Alpine edge.
# Вызывается из build/image.sh, когда корень образа уже есть. С ключом --ready только собирает офис.
set -euo pipefail

AGOS_ROOT=$(cd "$(dirname "$0")/.." && pwd)
cd "$AGOS_ROOT"
# shellcheck source=build/common.sh
. build/common.sh

TOOL="$AGOS_ROOT/.build/alpine"
ROOTFS="$TOOL/work/rootfs"
# Собирается долго, поэтому готовый лежит рядом с пакетами под номером своих исходников.
READY=".packages/genoffice-$(apps/genoffice/fetch.sh --id)"

if [ ! -d "$READY" ]; then
	echo "agos: сборка офиса"
	ensure_toolroot "$TOOL"
	apps/genoffice/fetch.sh "$TOOL/office/src"
	tool_sh "HOME=/office npm_config_cache=/office/npm CARGO_HOME=/shell/cargo /office/src/.agos/build /office/src /office/ready"
	mkdir -p .packages
	rm -rf .packages/genoffice-*
	mv "$TOOL/office/ready" "$READY"
fi
[ "${1:-}" != --ready ] || exit 0

electron=$(mktemp -d)
trap 'rm -rf "$electron"' EXIT
apps/genoffice/electron.sh .packages/edge "$electron"
apps/genoffice/install "$READY" "$electron/electron" "$ROOTFS"
# Electron собран для более новой Alpine: все его библиотеки должны найтись в образе.
for file in agos-office resources/native/xlsx-sidecar; do
	chroot "$ROOTFS" /usr/bin/ldd "/usr/lib/agos-genoffice/$file" > "$electron/ldd" 2>&1 ||
		{ grep -i "error\|not found" "$electron/ldd" >&2; die "офис не сходится с библиотеками образа: $file"; }
done
du -sm "$ROOTFS/usr/lib/agos-genoffice"
