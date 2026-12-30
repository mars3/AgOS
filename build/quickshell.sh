#!/bin/bash
# Quickshell в образе (ADR 0039): рисует экран AgOS. Вызывается из build/image.sh, когда корень образа уже есть.
# С ключом --ready только собирает.
set -euo pipefail

AGOS_ROOT=$(cd "$(dirname "$0")/.." && pwd)
cd "$AGOS_ROOT"
# shellcheck source=build/common.sh
. build/common.sh

TOOL="$AGOS_ROOT/.build/alpine"
ROOTFS="$TOOL/work/rootfs"
# Меняется редко, поэтому готовый лежит рядом с пакетами под номером своих исходников.
# Qt обещает неизменными не все свои части, поэтому в номере и версия Qt.
qt=$(awk '$1 == "qt6-qtdeclarative" { print $2 }' packages.lock)
READY=".packages/quickshell-$(apps/quickshell/fetch.sh --id)-$qt"

if [ ! -d "$READY" ]; then
	echo "agos: сборка Quickshell"
	ensure_toolroot "$TOOL"
	apps/quickshell/fetch.sh "$TOOL/quickshell/src"
	rm -rf "$TOOL/quickshell/ready"
	tool_sh "/quickshell/src/.agos/build /quickshell/src /quickshell/ready"
	mkdir -p .packages
	rm -rf .packages/quickshell-*
	mv "$TOOL/quickshell/ready" "$READY"
fi
[ "${1:-}" != --ready ] || exit 0

cp -a "$READY/." "$ROOTFS/"
chroot "$ROOTFS" /usr/bin/quickshell --version || die "Quickshell не сходится с библиотеками образа"
