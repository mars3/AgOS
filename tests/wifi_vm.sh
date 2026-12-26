#!/bin/bash
# Служба agos-wifi на настоящем ядре: виртуальная сетевая карта в порту PCIe пропадает, теряет драйвер,
# не включается, и служба должна её вернуть. Образ AgOS не собирается (ADR 0041).
# KERNEL и MODULES: своё ядро. Без них берётся linux-lts той же Alpine, что в образе. Нужны Docker и QEMU.
set -euo pipefail
cd "$(dirname "$0")/.."
out=$PWD/.build/wifi-check
rm -rf "$out" && mkdir -p "$out/lib"
if [ -z "${KERNEL:-}" ]; then
	docker run --rm -v "$out:/out" alpine:3.25.1 sh -c 'apk add --no-cache -q linux-lts && cp /boot/vmlinuz-lts /out/vmlinuz && cp -r /lib/modules /out/'
	KERNEL=$out/vmlinuz MODULES=$(echo "$out"/modules/*)
fi
ver=$(basename "$MODULES")
mkdir -p "$out/base/lib"
ln -s "$(dirname "$MODULES")" "$out/base/lib/modules"
/sbin/modprobe -d "$out/base" -S "$ver" --show-depends -a e1000e mac80211_hwsim | awk '$1 == "insmod" { print $2 }' | sort -u > "$out/list"
# busybox в Alpine не читает модули .zst: они бывают у чужих ядер.
while read -r file; do
	to=$out/lib/$ver/${file#*"/$ver/"}
	install -D -m 0644 "$file" "$to"
	case "$to" in *.zst) zstd -dq --rm "$to" ;; esac
done < "$out/list"
cp "$MODULES"/modules.order "$MODULES"/modules.builtin "$MODULES"/modules.builtin.modinfo "$out/lib/$ver/"
docker run --rm -v "$PWD:/repo:ro" -v "$out:/out" alpine:3.25.1 sh -ec '
	mkdir -p /root-vm/dev /root-vm/proc /root-vm/sys && cd /root-vm
	cp -a /bin /sbin /lib /usr /etc . && rm -rf lib/modules && cp -r /out/lib lib/modules
	chroot . /sbin/depmod "$1"
	install -D -m 0755 /repo/wifi/agos-wifi usr/libexec/agos-wifi
	install -m 0755 /repo/tests/wifi/inside.sh init
	find . | cpio -o -H newc | gzip -1 > /out/initrd.gz' sh "$ver"
accel=tcg
[ ! -w /dev/kvm ] || accel=kvm
timeout 300 qemu-system-x86_64 -machine q35 -accel $accel -cpu max -smp 2 -m 1024 -nodefaults -no-reboot -display none -serial stdio \
	-kernel "$KERNEL" -initrd "$out/initrd.gz" -append "console=ttyS0 quiet panic=-1" \
	-device pcie-root-port,id=wifi0,chassis=1,hotplug=off -device e1000e,bus=wifi0 | tee "$out/log"
grep -q '^ВСЁ ПРОШЛО' "$out/log"
