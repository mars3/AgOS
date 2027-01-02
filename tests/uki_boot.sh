#!/bin/bash
# UKI грузится через systemd-boot (ADR 0050, 0072). Полный образ не нужен и не собирается:
# берутся ядро и настоящие image/init, build/esp.sh, build/secureboot.sh, agos-update и
# список features из build/image.sh, а системой служит голый Alpine. Здесь собираются
# диски, загрузки в QEMU ведёт tests/uki_boot.py.
#
# Нужны root, /dev/kvm и сеть, на самой машине qemu-system-x86, ovmf, virt-fw-vars,
# sbsigntool, mtools, openssl и agos-update, собранный под musl:
#   cargo build --release --locked --target x86_64-unknown-linux-musl --manifest-path update/Cargo.toml
set -euo pipefail

AGOS_ROOT=$(cd "$(dirname "$0")/.." && pwd)
cd "$AGOS_ROOT"
# shellcheck source=build/common.sh
. build/common.sh
# shellcheck source=build/esp.sh
. build/esp.sh

[ -e /dev/kvm ] || die "нет /dev/kvm"
UPDATE="$AGOS_ROOT/update/target/x86_64-unknown-linux-musl/release/agos-update"
[ -x "$UPDATE" ] || die "нет agos-update под musl, команда в начале файла"
for tool in qemu-system-x86_64 virt-fw-vars sbsign mcopy openssl; do
	command -v "$tool" >/dev/null || die "нет программы $tool"
done
TOOL="$AGOS_ROOT/.build/alpine"
WORK="$TOOL/work"
ROOTFS="$WORK/rootfs"

drop_mounts "$TOOL"
ensure_toolroot "$TOOL"
rm -rf "$WORK"
mkdir -p "$ROOTFS"
cp build/repositories build/gpt.sfdisk "$WORK/"

echo "uki: пакеты"
tool_sh "apk add --no-cache sfdisk dosfstools squashfs-tools mtools" || true
tool_sh "apk info -e sfdisk dosfstools squashfs-tools mtools" >/dev/null
tool_sh "apk add --root /work/rootfs --initdb --keys-dir /etc/apk/keys --repositories-file /work/repositories \
	alpine-base linux-lts mkinitfs cryptsetup btrfs-progs sfdisk kbd systemd-boot systemd-efistub openssl" || true
for pkg in linux-lts mkinitfs cryptsetup systemd-boot systemd-efistub openssl; do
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

echo "uki: тестовые ключи"
# Только для этого прогона: ключ Secure Boot и ключ обновлений человек делает сам.
KEYS=$(mktemp -d)
trap 'rm -rf "$KEYS"' EXIT
for name in db update; do
	openssl req -x509 -newkey rsa:2048 -nodes -days 2 -subj "/CN=AgOS test $name, do not trust/" \
		-keyout "$KEYS/$name.key" -out "$KEYS/$name.crt" 2>/dev/null
done

# То из настоящей системы, на что смотрят image/init и agos-update.
mkdir -p "$ROOTFS/var/agos/etc-upper" "$ROOTFS/var/agos/etc-work" "$ROOTFS/var/agos/models" \
	"$ROOTFS/var/agos/update" "$ROOTFS/usr/share/agos" "$ROOTFS/etc/agos" "$ROOTFS/media/pkg"
echo uki-test > "$ROOTFS/usr/share/agos/build-id"
: > "$ROOTFS/usr/share/agos/models.sha256"
# /dev/stdin в настоящей системе заводит служба devfs, а agos-update через него
# отдаёт openssl подписанный манифест.
printf '%s\n' '::sysinit:/bin/ln -sfn /proc/self/fd /dev/fd' '::sysinit:/bin/ln -sfn /proc/self/fd/0 /dev/stdin' \
	'ttyS0::respawn:/sbin/getty -L 115200 ttyS0 vt100' > "$ROOTFS/etc/inittab"
install -m 0755 "$UPDATE" "$ROOTFS/usr/sbin/agos-update"
install -m 0644 "$KEYS/update.crt" "$ROOTFS/usr/share/agos/agos-update.crt"
echo 'source=/media/pkg' > "$ROOTFS/etc/agos/update.conf"
chmod 0644 "$ROOTFS/etc/agos/update.conf"
echo 'VERSION=0.8' > "$ROOTFS/etc/agos-release"
grep -E 'CONFIG_(SECURITY_LOCKDOWN_LSM|LOCK_DOWN_[A-Z_]+|MODULE_SIG[A-Z_]*)[= ]' "$ROOTFS"/boot/config-* | sed 's/^/uki: ядро: /' || true

echo "uki: ESP и диски"
truncate -s $((512 << 20)) "$WORK/esp.img"
tool_sh "mkfs.vfat -F 32 -n ESP /work/esp.img"
make_esp_tree esp-tree
for pair in "agos-a/agos.efi agos.slot=a" "agos-b/agos.efi agos.slot=b" \
	"agos-a/safe.efi agos.safe=1" "agos-b/safe.efi agos.safe=1"; do
	read -r file want <<< "$pair"
	tool_sh "apk info -e binutils >/dev/null || apk add --no-cache binutils" >/dev/null
	tool_sh "objcopy -O binary --only-section=.cmdline /work/esp-tree/$file /work/cmdline"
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

# UKI, который не доходит до init: вместо initramfs мусор, ядро паникует.
head -c 65536 /dev/urandom > "$WORK/broken-initramfs"
tool_sh "efi-mkuki -c 'agos.slot=a panic=10 console=ttyS0,115200' -r /work/rootfs/etc/os-release \
	-S /work/rootfs/usr/lib/systemd/boot/efi/linuxx64.efi.stub -o /work/broken.efi \
	/work/rootfs/boot/vmlinuz-lts /work/broken-initramfs"

echo "uki: пакет обновления"
# Новая версия отличается словом в командной строке: по нему видно, что загрузилась она.
make_esp_tree new-tree agos.test=new
PKG="$WORK/package"
mkdir -p "$PKG"
cp "$WORK/system.img" "$PKG/system.squashfs"
cp "$WORK/new-tree/agos-a/agos.efi" "$PKG/agos-a.efi"
cp "$WORK/new-tree/agos-a/safe.efi" "$PKG/agos-a-safe.efi"
cp "$WORK/new-tree/agos-b/agos.efi" "$PKG/agos-b.efi"
cp "$WORK/new-tree/agos-b/safe.efi" "$PKG/agos-b-safe.efi"
python3 -B -c 'import pathlib, sys
sys.path.insert(0, "build")
import bundle
bundle.write_manifest(pathlib.Path(sys.argv[1]), "0.9")' "$PKG"
build/secureboot.sh package "$PKG" "$KEYS/db.key" "$KEYS/db.crt"
openssl cms -sign -binary -in "$PKG/manifest" -signer "$KEYS/update.crt" -inkey "$KEYS/update.key" \
	-outform DER -out "$PKG/manifest.sig"
tool_sh "mksquashfs /work/package /work/package.img -noappend -no-progress -quiet -all-root -noD"

echo "uki: подписанный диск"
cp --sparse=always "$WORK/disk.img" "$WORK/signed.img"
build/secureboot.sh image "$WORK/signed.img" "$KEYS/db.key" "$KEYS/db.crt"

python3 tests/uki_boot.py "$WORK" "$KEYS/db.crt"
