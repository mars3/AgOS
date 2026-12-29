#!/bin/bash
# Загрузка agos.img в QEMU. Без переменных — интерактивная консоль.
# Сам образ не меняется: машина работает с копией build/out/disk.img на 32 ГиБ.
# Копия, а с ней пароль и данные, живёт до следующей сборки образа.
# AGOS_MONITOR=1 — монитор QEMU в сокете monitor.sock, через него тест нажимает клавиши.
# AGOS_USB=1 — образ виден как USB-флешка.
# AGOS_SLOW=1 — диск не быстрее дешёвой флешки, так меряет tests/speed_boot.py.
# AGOS_MEMORY, AGOS_CPUS — память в МиБ и ядра.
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
DISK="$AGOS_ROOT/build/out/disk.img"
if [ ! -f "$DISK" ] || [ "$IMG" -nt "$DISK" ]; then
	cp --sparse=always "$IMG" "$DISK"
	truncate -s 32G "$DISK"
fi
# Жёсткая ссылка: QEMU видит тот же файл диска без подключения репозитория.
ln -f "$DISK" "$TOOL/work/disk.img" || die "корень сборки должен быть на том же диске, что и образ"

serial_args="-nographic -smbios type=1,product=agos-console"
if [ "${AGOS_MONITOR:-}" = 1 ]; then
	serial_args="-display none -serial stdio -monitor unix:/work/monitor.sock,server=on,wait=off"
fi

disk_args=(-blockdev driver=file,node-name=img,filename=/work/disk.img)
if [ "${AGOS_SLOW:-}" = 1 ]; then
	disk_args+=(-object throttle-group,id=slow,x-bps-read=25000000,x-iops-read=1500,x-bps-write=8000000,x-iops-write=100
		-blockdev driver=raw,node-name=fast,file=img -blockdev driver=throttle,node-name=hd,throttle-group=slow,file=fast)
else
	disk_args+=(-blockdev driver=raw,node-name=hd,file=img)
fi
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
	-m "${AGOS_MEMORY:-4096}" \
	-smp "${AGOS_CPUS:-2}" \
	-no-reboot \
	$serial_args \
	-drive if=pflash,format=raw,readonly=on,file=/usr/share/OVMF/OVMF_CODE.fd \
	-drive if=pflash,format=raw,file=/work/ovmf-vars.fd \
	"${disk_args[@]}"
