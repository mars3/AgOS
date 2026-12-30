#!/bin/bash
# UKI грузится через systemd-boot (ADR 0050). Полный образ не нужен и не собирается:
# берутся ядро и настоящие image/init, build/esp.sh и список features из build/image.sh. В образ UKI пока не идёт (ADR 0063),
# а системой служит голый Alpine. Проверяется, что в UKI нет видеокарт, что он
# укладывается в предел и что с ним init доходит до вопроса о пароле и до
# безопасного режима. Нужны root, /dev/kvm и сеть.
set -euo pipefail

AGOS_ROOT=$(cd "$(dirname "$0")/.." && pwd)
cd "$AGOS_ROOT"
# shellcheck source=build/common.sh
. build/common.sh
# shellcheck source=build/esp.sh
. build/esp.sh

[ -e /dev/kvm ] || die "нет /dev/kvm"
TOOL="$AGOS_ROOT/.build/alpine"
WORK="$TOOL/work"
ROOTFS="$WORK/rootfs"

drop_mounts "$TOOL"
ensure_toolroot "$TOOL"
rm -rf "$WORK"
mkdir -p "$ROOTFS"
cp build/repositories build/gpt.sfdisk "$WORK/"

echo "uki: пакеты"
tool_sh "apk add --no-cache sfdisk dosfstools squashfs-tools mtools qemu-system-x86_64 ovmf" || true
tool_sh "apk info -e sfdisk dosfstools squashfs-tools mtools qemu-system-x86_64 ovmf" >/dev/null
tool_sh "apk add --root /work/rootfs --initdb --keys-dir /etc/apk/keys --repositories-file /work/repositories \
	alpine-base linux-lts mkinitfs cryptsetup btrfs-progs sfdisk kbd systemd-boot systemd-efistub" || true
for pkg in linux-lts mkinitfs cryptsetup systemd-boot systemd-efistub; do
	tool_sh "apk --root /work/rootfs info -e $pkg" >/dev/null || die "не встал пакет $pkg"
done
# Строка для packages.lock: заглушка попадает в образ, поэтому версия закрепляется.
tool_sh "cd /work && apk fetch --repositories-file /work/repositories --no-cache systemd-efistub" >/dev/null
for apk in "$WORK"/systemd-efistub-*.apk; do
	name=${apk##*/systemd-efistub-}
	echo "uki: packages.lock: systemd-efistub ${name%.apk} $(sha256sum "$apk" | cut -d' ' -f1)"
done

chroot "$ROOTFS" /bin/busybox --install -s
install -m 0644 image/agos.files image/agos.modules "$ROOTFS/etc/mkinitfs/features.d/"
install -D -m 0755 image/init "$ROOTFS/usr/share/agos/init"
install -m 0644 image/boot.sh "$ROOTFS/usr/share/agos/boot.sh"
for size in 16 32; do
	zcat "$ROOTFS/usr/share/consolefonts/latarcyrheb-sun$size.psfu.gz" > "$ROOTFS/usr/share/agos/console$size.psfu"
done
grep -o "'features=\"[^\"]*\"'" build/image.sh | tr -d "'" > "$ROOTFS/etc/mkinitfs/mkinitfs.conf"
grep -q agos "$ROOTFS/etc/mkinitfs/mkinitfs.conf" || die "в build/image.sh не нашёлся список features"
set -- "$ROOTFS"/lib/modules/*
kver=$(basename "$1")
chroot "$ROOTFS" /sbin/depmod "$kver"
chroot "$ROOTFS" /sbin/mkinitfs -i /usr/share/agos/init -o /boot/initramfs-lts "$kver"
tool_sh "zcat /work/rootfs/boot/initramfs-lts | cpio -t" > "$WORK/initramfs.txt" 2>/dev/null
check_initramfs "$WORK/initramfs.txt"
ls -l "$ROOTFS/boot/vmlinuz-lts" "$ROOTFS/boot/initramfs-lts"

echo "uki: ESP и диск"
truncate -s $((512 << 20)) "$WORK/esp.img"
tool_sh "mkfs.vfat -F 32 -n ESP /work/esp.img"
make_esp_tree esp-tree
for pair in "agos-a/agos.efi agos.slot=a" "agos-b/agos.efi agos.slot=b" "agos-b/safe.efi agos.safe=1"; do
	read -r file want <<< "$pair"
	tool_sh "apk info -e binutils >/dev/null && objcopy -O binary --only-section=.cmdline /work/esp-tree/$file /work/cmdline"
	grep -q "$want" "$WORK/cmdline" || die "в $file нет $want"
done
tool_sh "cd /work/esp-tree && mcopy -s -i /work/esp.img EFI loader agos-a agos-b ::/"
# Прошивки лежат в корне при сборке initramfs, чтобы было чему в него не попасть.
# Самой проверочной системе они не нужны и в раздел не помещаются.
tool_sh "mksquashfs /work/rootfs /work/system.img -comp zstd -noappend -no-progress -quiet -wildcards -e 'boot/*' 'lib/firmware/*' 'usr/lib/firmware/*'"
[ "$(stat -c %s "$WORK/system.img")" -le $((512 << 20)) ] || die "проверочная система не помещается в раздел"

truncate -s 6G "$WORK/disk.img"
tool_sh "printf '%s\n' 'label: gpt' 'size=512MiB, type=uefi, name=\"esp\"' 'size=512MiB, type=linux, name=\"agos-a\"' \
	'size=512MiB, type=linux, name=\"agos-b\"' 'size=16MiB, type=linux, name=\"agos-models\"' | sfdisk -q /work/disk.img"
part() { dd if="$1" of="$WORK/disk.img" bs=1M seek="$2" conv=notrunc,sparse status=none; }
part "$WORK/esp.img" 1
part "$WORK/system.img" 513
part "$WORK/system.img" 1025

# boot <файл вывода> <строка, которой ждать>
boot() {
	log="$WORK/$1"
	: > "$log"
	rm -f "$WORK/qemu.pid"
	cp "$TOOL/usr/share/OVMF/OVMF_VARS.fd" "$WORK/vars.fd"
	in_tool /usr/bin/qemu-system-x86_64 -machine q35,accel=kvm -cpu host -m 2048 -no-reboot \
		-display none -serial stdio -monitor none -pidfile /work/qemu.pid \
		-drive if=pflash,format=raw,readonly=on,file=/usr/share/OVMF/OVMF_CODE.fd \
		-drive if=pflash,format=raw,file=/work/vars.fd \
		-drive if=virtio,format=raw,file=/work/disk.img < /dev/null > "$log" 2>&1 &
	qemu=$!
	for _ in $(seq 120); do
		grep -qF "$2" "$log" && break
		kill -0 "$qemu" 2>/dev/null || break
		sleep 1
	done
	# $qemu это оболочка вокруг in_tool. Сам QEMU держит диск, гасим его по его номеру.
	[ ! -s "$WORK/qemu.pid" ] || kill "$(cat "$WORK/qemu.pid")" 2>/dev/null || true
	rm -f "$WORK/qemu.pid"
	wait "$qemu" 2>/dev/null || true
	grep -qF "$2" "$log" || { tail -n 40 "$log"; die "не дождались «$2»"; }
	echo "uki: есть «$2»"
}

echo "uki: обычная загрузка"
boot normal.log "Новый пароль:"

echo "uki: попытки кончились, остаётся безопасный режим"
for slot in a b; do
	tool_sh "mren -i /work/disk.img@@1M ::/loader/entries/agos-$slot+1.conf ::/loader/entries/agos-$slot+0-1.conf"
done
boot safe.log "Безопасный режим"
echo "uki: всё сошлось"
