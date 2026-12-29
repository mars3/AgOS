#!/bin/sh
# Таблица исправлений железа на выдуманных компьютерах (ADR 0046). Нужен только sh.
set -eu
cd "$(dirname "$0")/.."
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
mkdir -p "$tmp/sys/class/dmi/id" "$tmp/sys/bus/pci/devices/1"
dev=$tmp/sys/bus/pci/devices/1
echo 0x8086 > "$dev/vendor"
echo 0x3198 > "$dev/device"
echo 0x1043 > "$dev/subsystem_vendor"
echo 0x1f8e > "$dev/subsystem_device"

run() {
	echo "$1" > "$tmp/sys/class/dmi/id/product_name"
	AGOS_SYSROOT=$tmp sh hw/agos-hwquirks "$2" "$tmp/out" > /dev/null
	got=$(cat "$tmp/out")
	[ "$got" = "$3" ] || {
		echo "компьютер «$1»: ждали «$3», вышло «$got»"
		exit 1
	}
}

run "VivoBook_ASUSLaptop X515MA_X515MA" hw/quirks "options snd-hda-intel model=alc255-acer"
run "ROG Strix G531GD" hw/quirks ""

cat > "$tmp/table" <<'T'
sub:1043:1f8e  snd-hda-intel  model=a
pci:8086:3198  i915           enable_psr=0 enable_fbc=1
pci:10de:1c8d  nouveau        x=1
dmi:ROG?Strix* asus-wmi       y=2
dmi:*          bad/module     z=1
dmi:*          evil           a=$(reboot)
dmi:*          evil           a=1;reboot
T
run "ROG Strix G531GD" "$tmp/table" "options snd-hda-intel model=a
options i915 enable_psr=0 enable_fbc=1
options asus-wmi y=2"
echo "Исправления железа проверены"
