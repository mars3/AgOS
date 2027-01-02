#!/bin/bash
# Своё ядро от начала до конца (ADR 0074): настоящий agos-kernel собирает ядро с настройками
# Alpine в среде Ubuntu, делает пакет, и это ядро с новым initramfs грузится в QEMU до вопроса
# о пароле. Образ AgOS не собирается: системой служит голый Alpine. Долго, часы.
# Нужны root, /dev/kvm, сеть, bwrap, cpio, squashfs-tools на этой машине.
set -euo pipefail

AGOS_ROOT=$(cd "$(dirname "$0")/.." && pwd)
cd "$AGOS_ROOT"
# shellcheck source=build/common.sh
. build/common.sh

[ -e /dev/kvm ] || die "нет /dev/kvm"
TOOL="$AGOS_ROOT/.build/alpine"
WORK="$TOOL/work"
ROOTFS="$WORK/rootfs"
T="$AGOS_ROOT/.build/kernel-test"

drop_mounts "$TOOL"
ensure_toolroot "$TOOL"
rm -rf "${WORK:?}"
mkdir -p "$ROOTFS" "$T/state/patches" "$T/base" "$T/package"
cp build/repositories "$WORK/"

echo "kernel: пакеты"
tool_sh "apk add --no-cache sfdisk squashfs-tools qemu-system-x86_64 binutils" || true
tool_sh "apk info -e sfdisk squashfs-tools qemu-system-x86_64 binutils" >/dev/null
tool_sh "apk add --root /work/rootfs --initdb --keys-dir /etc/apk/keys --repositories-file /work/repositories \
	alpine-base linux-lts mkinitfs cryptsetup btrfs-progs sfdisk kbd systemd-efistub" || true
for pkg in linux-lts mkinitfs cryptsetup; do
	tool_sh "apk --root /work/rootfs info -e $pkg" >/dev/null || die "не встал пакет $pkg"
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
stock=$(basename "$1")
ROOTFS="$ROOTFS" build/kernel.sh
tool_sh "mksquashfs /work/rootfs /work/base.img -comp zstd -noappend -no-progress -quiet -wildcards -e 'boot/*' 'lib/firmware/*' 'usr/lib/firmware/*'"
mount -t squashfs -o ro,loop "$WORK/base.img" "$T/base"

echo "kernel: сборка из $stock"
echo 'CONFIG_DEFAULT_HOSTNAME="agos-kernel-test"' > "$T/state/config"
cat > "$T/state/patches/test.patch" <<'PATCH'
--- /dev/null
+++ b/Documentation/agos-test.txt
@@ -0,0 +1 @@
+agos
PATCH
echo "VERSION=проверка 0.9" > "$T/release"
export AGOS_KERNEL="$T/state" AGOS_UBUNTU="$T/ubuntu" AGOS_UBUNTU_TOOL="$AGOS_ROOT/programs/agos-ubuntu" AGOS_BASE="$T/base" \
	AGOS_KERNEL_CONFIG="$ROOTFS/usr/share/agos/kernel/config" AGOS_PACKAGE="$T/package" AGOS_RELEASE="$T/release" \
	AGOS_UNAME="$stock" AGOS_KERNEL_GB=8
began=$(date +%s)
kernel/agos-kernel start
# Без конвейера: head закрыл бы его раньше, и с pipefail цикл кончился бы посреди сборки.
while state=$(kernel/agos-kernel status); [[ $state == "Сборка идёт."* ]]; do
	sleep 300
	tail -n 3 "$T/state/log"
	df -h "$AGOS_ROOT" | tail -n 1
done
tail -n 40 "$T/state/log"
echo "--- первые ошибки в журнале сборки ---"
grep -n -B3 -m 20 -E 'error:|\*\*\*|not found|No such file' "$T/state/log" || true
W="$AGOS_UBUNTU/root/var/agos-kernel"
[ -f "$W/out/release" ] || die "ядро не собралось"
new=$(cat "$W/out/release")
echo "kernel: собрано $new за $((($(date +%s) - began) / 60)) мин"
[ "$new" = "${stock%-lts}-agos" ] || die "неожиданный выпуск $new"
grep -q '^CONFIG_DEFAULT_HOSTNAME="agos-kernel-test"' "$W"/linux-*/.config || die "настройка человека не применилась"
ls "$W"/linux-*/Documentation/agos-test.txt > /dev/null || die "правка не наложилась"
du -sh "$W"/linux-* "$W/out"

echo "kernel: пакет"
kernel/agos-kernel package
ls -l "$T/package"
(cd "$T/package" && awk '$1 == "file" { print $2 "  " $4 }' manifest | sha256sum -c -)
awk -v d="$W/pack/" 'index($2, d) == 1 { exit 1 }' /proc/mounts || die "остались подключения в pack"
umount "$T/base"

echo "kernel: загрузка своего ядра"
cp "$T/package/system.squashfs" "$T/package/agos-a.efi" "$WORK/"
# Ядро, initramfs и командная строка достаются из самого UKI: грузится то, что уедет на диск.
tool_sh "cd /work && for s in linux initrd cmdline; do objcopy -O binary --only-section=.\$s agos-a.efi uki.\$s; done"
grep -q "agos.slot=a " "$WORK/uki.cmdline" || die "в agos-a.efi нет agos.slot=a"
[ "$(stat -c %s "$WORK/system.squashfs")" -le $((2048 << 20)) ] || die "проверочная система не помещается в раздел"
# init требует не меньше 3 ГиБ свободного под данные. Файл разреженный, места не занимает.
truncate -s 8G "$WORK/disk.img"
tool_sh "printf '%s\n' 'label: gpt' 'size=2GiB, type=linux, name=\"agos-a\"' 'size=16MiB, type=linux, name=\"agos-models\"' | sfdisk -q /work/disk.img"
dd if="$WORK/system.squashfs" of="$WORK/disk.img" bs=1M seek=1 conv=notrunc,sparse status=none
log="$WORK/boot.log"
: > "$log"
in_tool /usr/bin/qemu-system-x86_64 -machine q35,accel=kvm -cpu host -m 2048 -no-reboot \
	-display none -serial stdio -monitor none -pidfile /work/qemu.pid \
	-kernel /work/uki.linux -initrd /work/uki.initrd -append "agos.slot=a panic=10 console=ttyS0,115200" \
	-drive if=virtio,format=raw,file=/work/disk.img < /dev/null > "$log" 2>&1 &
qemu=$!
for _ in $(seq 180); do
	grep -qF "Новый пароль:" "$log" && break
	kill -0 "$qemu" 2>/dev/null || break
	sleep 1
done
[ ! -s "$WORK/qemu.pid" ] || kill "$(cat "$WORK/qemu.pid")" 2>/dev/null || true
wait "$qemu" 2>/dev/null || true
grep -qF "Linux version $new" "$log" || echo "kernel: строки версии в консоли нет"
grep -qF "Новый пароль:" "$log" || { tail -n 60 "$log"; die "своё ядро не дошло до вопроса о пароле"; }
echo "kernel: своё ядро $new дошло до вопроса о пароле, всё сошлось"
