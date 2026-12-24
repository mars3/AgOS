#!/bin/bash
# Загрузка agos.img в QEMU. Без переменных — интерактивная консоль.
# AGOS_BOOT_CHECK=1 — молча, журнал в build/out/serial.log. Останавливает её вызвавший тест.
# AGOS_USB=1 — образ виден как USB-флешка.
# AGOS_OTHER_DISK=файл — второй диск, как диск с Windows в настоящем ПК.
set -euo pipefail

AGOS_ROOT=$(cd "$(dirname "$0")/.." && pwd)
cd "$AGOS_ROOT"
# shellcheck source=build/common.sh
. build/common.sh

IMG="$AGOS_ROOT/build/out/agos.img"
[ -f "$IMG" ] || die "нет $IMG, сначала: make image"

TOOL="${AGOS_TOOLROOT:-$AGOS_ROOT/.build/alpine}"
drop_mounts "$TOOL/work"
drop_mounts "$TOOL/dev/kvm"
ensure_toolroot "$TOOL"
mkdir -p "$TOOL/work"
if [ ! -x "$TOOL/usr/bin/qemu-system-x86_64" ]; then
	echo "agos: QEMU в корень сборки"
	tool_sh "apk add --no-cache qemu-system-x86_64 ovmf" || true
fi
[ -x "$TOOL/usr/bin/qemu-system-x86_64" ] || die "QEMU не установился"
[ -e /dev/kvm ] || die "нет /dev/kvm, загрузка на TCG здесь не принимается"

install -m 0644 "$TOOL/usr/share/OVMF/OVMF_VARS.fd" "$TOOL/work/ovmf-vars.fd"
# Жёсткая ссылка: QEMU видит тот же файл образа без подключения репозитория.
ln -f "$IMG" "$TOOL/work/agos.img" || die "корень сборки должен быть на том же диске, что и образ"

serial_args="-nographic"
if [ "${AGOS_BOOT_CHECK:-}" = 1 ]; then
	: > "$AGOS_ROOT/build/out/serial.log"
	ln -f "$AGOS_ROOT/build/out/serial.log" "$TOOL/work/serial.log"
	serial_args="-display none -monitor none -serial file:/work/serial.log"
fi

disk_args=(-blockdev driver=file,node-name=img,filename=/work/agos.img -blockdev driver=raw,node-name=hd,file=img)
if [ "${AGOS_USB:-}" = 1 ]; then
	disk_args+=(-device qemu-xhci -device usb-kbd -device usb-storage,id=stick,drive=hd,removable=on,bootindex=0)
else
	disk_args+=(-device virtio-blk-pci,drive=hd,bootindex=0)
fi
if [ -n "${AGOS_OTHER_DISK:-}" ]; then
	ln -f "$AGOS_OTHER_DISK" "$TOOL/work/other.img" || die "второй диск должен лежать рядом с образом"
	disk_args+=(-drive if=none,id=other,format=raw,file=/work/other.img -device virtio-blk-pci,drive=other)
fi

# Образ лежит на /work, прошивка — в корне Alpine.
in_tool /usr/bin/qemu-system-x86_64 \
	-machine q35,accel=kvm \
	-cpu host \
	-m 4096 \
	-smp 2 \
	-no-reboot \
	$serial_args \
	-drive if=pflash,format=raw,readonly=on,file=/usr/share/OVMF/OVMF_CODE.fd \
	-drive if=pflash,format=raw,file=/work/ovmf-vars.fd \
	"${disk_args[@]}"
