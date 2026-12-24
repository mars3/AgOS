#!/bin/bash
# Загрузка agos.img в QEMU. Без переменных — интерактивная консоль.
# AGOS_BOOT_CHECK=1 — молча, журнал в build/out/serial.log, выход по таймауту.
set -euo pipefail

AGOS_ROOT=$(cd "$(dirname "$0")/.." && pwd)
cd "$AGOS_ROOT"
# shellcheck source=build/common.sh
. build/common.sh

IMG="${AGOS_IMAGE:-$AGOS_ROOT/build/out/agos.img}"
case "$IMG" in
	/*) ;;
	*) IMG="$AGOS_ROOT/$IMG" ;;
esac
[ -f "$IMG" ] || die "нет $IMG, сначала: make image"
rel=${IMG#"$AGOS_ROOT"/}
qemu_img="/work/$rel"

TOOL="${AGOS_TOOLROOT:-$AGOS_ROOT/.build/alpine}"
ensure_toolroot "$TOOL"
bind_work "$TOOL"
if [ ! -x "$TOOL/usr/bin/qemu-system-x86_64" ]; then
	echo "agos: QEMU в корень сборки"
	tool_sh "apk add --no-cache qemu-system-x86_64 ovmf" || true
fi
[ -x "$TOOL/usr/bin/qemu-system-x86_64" ] || die "QEMU не установился"
[ -e /dev/kvm ] || die "нет /dev/kvm, загрузка на TCG здесь не принимается"

# Устройство kvm должно быть видно внутри корня.
if [ ! -e "$TOOL/dev/kvm" ]; then
	mkdir -p "$TOOL/dev"
	touch "$TOOL/dev/kvm"
fi
if ! mountpoint -q "$TOOL/dev/kvm"; then
	mount --bind /dev/kvm "$TOOL/dev/kvm"
fi

install -m 0644 "$TOOL/usr/share/OVMF/OVMF_VARS.fd" "$AGOS_ROOT/build/out/ovmf-vars.fd"

serial_args="-nographic"
timeout_args=()
if [ "${AGOS_BOOT_CHECK:-}" = 1 ]; then
	rm -f "$AGOS_ROOT/build/out/serial.log"
	serial_args="-display none -monitor none -serial file:/work/build/out/serial.log"
	timeout_args=(timeout 180)
elif [ "${AGOS_BOOT_CHECK:-}" = m2 ]; then
	port="${AGOS_SERIAL_PORT:-44777}"
	serial_args="-display none -monitor none -serial tcp:127.0.0.1:${port},server=on,wait=on"
	timeout_args=(timeout 480)
elif [ "${AGOS_BOOT_CHECK:-}" = m3 ]; then
	port="${AGOS_SERIAL_PORT:-44777}"
	serial_args="-display none -monitor none -serial tcp:127.0.0.1:${port},server=on,wait=on"
	timeout_args=(timeout 180)
fi

foreign_args=()
if [ -n "${AGOS_FOREIGN_IMAGE:-}" ]; then
	case "$AGOS_FOREIGN_IMAGE" in
	"$AGOS_ROOT"/*) frel=${AGOS_FOREIGN_IMAGE#"$AGOS_ROOT"/} ;;
	*) die "чужой диск должен лежать в каталоге репозитория" ;;
	esac
	[ -f "$AGOS_FOREIGN_IMAGE" ] || die "нет чужого диска $AGOS_FOREIGN_IMAGE"
	foreign_args=(
		-drive "if=none,id=foreign,format=raw,file=/work/${frel}"
		-device virtio-blk-pci,drive=foreign
	)
fi

# Образ лежит на /work, прошивка — в корне Alpine.
exec "${timeout_args[@]}" chroot "$TOOL" /usr/bin/qemu-system-x86_64 \
	-machine q35,accel=kvm \
	-cpu host \
	-m 2048 \
	-smp 2 \
	-no-reboot \
	$serial_args \
	-drive if=pflash,format=raw,readonly=on,file=/usr/share/OVMF/OVMF_CODE.fd \
	-drive if=pflash,format=raw,file=/work/build/out/ovmf-vars.fd \
	-drive if=none,id=hd,format=raw,file="$qemu_img" \
	-device virtio-blk-pci,drive=hd \
	"${foreign_args[@]}"
