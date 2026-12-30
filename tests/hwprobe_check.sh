#!/bin/sh
# Ступени железа на выдуманных компьютерах (ADR 0045). Ничего не нужно, кроме sh и awk.
set -eu
cd "$(dirname "$0")/.."
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT

# Компьютер: память в МиБ, производитель, строка ядра, дальше видеокарты «производитель:устройство».
computer() {
	rm -rf "$tmp/sys" "$tmp/proc"
	mkdir -p "$tmp/proc" "$tmp/sys/class/dmi/id" "$tmp/sys/class/power_supply" "$tmp/sys/bus/pci/devices"
	echo "MemTotal: $(($1 * 1024)) kB" > "$tmp/proc/meminfo"
	echo "$2" > "$tmp/sys/class/dmi/id/sys_vendor"
	echo "$3" > "$tmp/proc/cmdline"
	shift 3
	n=0
	for card in "$@"; do
		n=$((n + 1))
		mkdir "$tmp/sys/bus/pci/devices/$n"
		echo 0x030000 > "$tmp/sys/bus/pci/devices/$n/class"
		echo "${card%:*}" > "$tmp/sys/bus/pci/devices/$n/vendor"
		echo "${card#*:}" > "$tmp/sys/bus/pci/devices/$n/device"
	done
}

want() {
	AGOS_SYSROOT=$tmp sh hw/agos-hwprobe "$tmp/tier"
	for line in "$@"; do
		grep -qx "$line" "$tmp/tier" || {
			echo "ждали $line, вышло:"
			cat "$tmp/tier"
			exit 1
		}
	done
}

# Ноутбук Марса: 24 ГБ, GTX 1050 рядом с Intel.
computer 23900 ASUSTeK "quiet" 0x8086:0x591b 0x10de:0x1c8d
mkdir "$tmp/sys/class/power_supply/BAT0"
want tier=large effects=full gpu=nvidia vm=0 battery=1 idle=300
computer 5800 Lenovo "quiet" 0x8086:0x5916
want tier=small effects=full gpu=intel battery=0
computer 1900 Acer "quiet" 0x8086:0x2a42
want tier=none effects=less gpu=intel-old
# Старая NVIDIA рядом с новой Intel не портит экран.
computer 8000 Dell "quiet" 0x10de:0x0a29 0x8086:0x3e92
want tier=large effects=full gpu=intel
computer 8000 QEMU "quiet" 0x1234:0x1111
want effects=less gpu=virtual vm=1
computer 8000 HP "agos.tier=small agos.effects=less agos.idle=30"
want tier=small effects=less idle=30 gpu=none
computer 8000 HP "agos.tier=огромная agos.idle=5x" 0x1002:0x73bf
want tier=large idle=300 effects=full gpu=amd
echo "Ступени железа проверены"
