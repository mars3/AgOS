#!/bin/bash
# Файловый менеджер в образе (ADR 0020): rustyfiles закреплённого коммита с заплаткой и темой AgOS.
# Вызывается из build/image.sh, когда корень образа уже есть.
set -euo pipefail

AGOS_ROOT=$(cd "$(dirname "$0")/.." && pwd)
cd "$AGOS_ROOT"
# shellcheck source=build/common.sh
. build/common.sh

TOOL="$AGOS_ROOT/.build/alpine"
ROOTFS="$TOOL/work/rootfs"
# Программа собирается долго, поэтому готовая лежит рядом с пакетами под номером своих исходников.
READY=".packages/rustyfiles-$(files/fetch.sh --id)"

if [ ! -d "$READY" ]; then
	echo "agos: сборка файлового менеджера"
	files/fetch.sh "$TOOL/files/src"
	cp files/build "$TOOL/files/build"
	tool_sh "CARGO_HOME=/shell/cargo CARGO_TARGET_DIR=/files/target /files/build /files/src /files/ready"
	mkdir -p .packages
	rm -rf .packages/rustyfiles-*
	mv "$TOOL/files/ready" "$READY"
fi
files/install "$READY" "$ROOTFS"
# Собран с библиотеками корня сборки, а работать будет с теми, что в packages.lock.
chroot "$ROOTFS" /usr/bin/ldd /usr/libexec/agos/rustyfiles || die "rustyfiles не сходится с библиотеками образа"
