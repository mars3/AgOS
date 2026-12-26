#!/bin/bash
# Закрытый драйвер NVIDIA в образе (ADR 0040). Вызывается из build/image.sh.
set -euo pipefail

AGOS_ROOT=$(cd "$(dirname "$0")/.." && pwd)
cd "$AGOS_ROOT"
# shellcheck source=build/common.sh
. build/common.sh

TOOL="$AGOS_ROOT/.build/alpine"
ROOTFS="$TOOL/work/rootfs"
WORK="$TOOL/work/gpu"

echo "agos: драйвер NVIDIA"
rm -rf "$WORK"
mkdir -p "$WORK/cache"
cp -r gpu "$WORK/src"
# Скачанное хранится рядом с пакетами Alpine.
for file in musl.tar.gz gcompat.tar.gz nvidia.run; do
	[ ! -f ".packages/gpu/$file" ] || cp ".packages/gpu/$file" "$WORK/cache/"
done
tool_sh "sh /work/gpu/src/build.sh /work/gpu/src /work/gpu/cache /work/gpu/out $(awk '$1 == "linux-lts" { print $2 }' packages.lock)"
mkdir -p .packages/gpu
cp "$WORK"/cache/musl.tar.gz "$WORK"/cache/gcompat.tar.gz "$WORK"/cache/nvidia.run .packages/gpu/
[ "$(ls "$WORK/out/lib/modules")" = "$(ls "$ROOTFS/lib/modules")" ] || die "модуль NVIDIA собран не для того ядра"

# В Alpine /lib может быть ссылкой на /usr/lib: копируем внутрь неё.
cp -a "$WORK/out/usr/." "$ROOTFS/usr/"
mkdir -p "$ROOTFS/lib/modules"
cp -a "$WORK/out/lib/modules/." "$ROOTFS/lib/modules/"
install -D -m 0755 gpu/agos-gpu "$ROOTFS/usr/libexec/agos-gpu"
install -m 0755 gpu/agos-gpu.openrc "$ROOTFS/etc/init.d/agos-gpu"
install -m 0644 gpu/modprobe.conf "$ROOTFS/etc/modprobe.d/agos-gpu.conf"
# Нет файла /run/agos/ld.path: программы ищут библиотеки как обычно.
ln -sfn /run/agos/ld.path "$ROOTFS/etc/ld-musl-x86_64.path"
rm -rf "$WORK"
