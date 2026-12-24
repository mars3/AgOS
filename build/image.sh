#!/bin/bash
# Пустой загружаемый образ M1: GPT, ESP, один корень ext4, консоль.
# Разделы не монтируются: на этой машине ядро не даёт mount блочного
# устройства. Файловые системы собираются в файлы и вкладываются в GPT.
set -euo pipefail

AGOS_ROOT=$(cd "$(dirname "$0")/.." && pwd)
cd "$AGOS_ROOT"
# shellcheck source=build/common.sh
. build/common.sh

TOOL="$AGOS_ROOT/.build/alpine"
WORK="$TOOL/work"
ROOTFS="$WORK/rootfs"
ESP_TREE="$WORK/esp-tree"
OUT="$AGOS_ROOT/build/out"
IMG="$WORK/agos.img"

drop_mounts "$TOOL"
echo "agos: пакеты по packages.lock"
python3 build/packages.py fetch

mkdir -p "$OUT"
ensure_toolroot "$TOOL"
rm -rf "$WORK"
mkdir -p "$WORK/packages"

echo "agos: инструменты сборки"
tool_sh "apk add --no-cache sfdisk dosfstools e2fsprogs mtools" || true
tool_sh "apk info -e sfdisk dosfstools e2fsprogs mtools" >/dev/null

echo "agos: корень пакетов"
mkdir -p "$ROOTFS" "$ESP_TREE"
while read -r name ver _; do
	case "$name" in ''|'#'*) continue ;; esac
	cp ".packages/$name-$ver.apk" "$WORK/packages/"
done < packages.lock
: > "$WORK/no-repositories"

# Ставятся сами файлы, без сети: взять другую версию apk неоткуда.
# Подпись Alpine на каждом файле apk проверяет, как и раньше.
set +e
tool_sh "apk add --root /work/rootfs --initdb --no-network \
	--keys-dir /etc/apk/keys \
	--repositories-file /work/no-repositories \
	/work/packages/*.apk"
set -e
python3 build/packages.py check --rootfs "$ROOTFS"
# Установка из файлов записывает в world хеши. Возвращаем обычный список.
sort build/world > "$ROOTFS/etc/apk/world"
for pkg in alpine-base linux-lts systemd-boot e2fsprogs; do
	tool_sh "apk --root /work/rootfs info -e $pkg" >/dev/null || die "не встал пакет $pkg"
done

# apk-tools 3 запускает скрипты через unshare. Здесь этот вызов запрещён,
# поэтому симлинки busybox ставятся той же командой, что в скрипте пакета.
chroot "$ROOTFS" /bin/busybox --install -s
if [ -x "$ROOTFS/bin/bbsuid" ]; then
	chroot "$ROOTFS" /bin/bbsuid --install || true
fi

mkdir -p "$ROOTFS/etc/apk/keys"
cp "$TOOL/etc/apk/keys/"*.pub "$ROOTFS/etc/apk/keys/"
cp build/repositories "$ROOTFS/etc/apk/repositories"
printf '%s\n' agos > "$ROOTFS/etc/hostname"
cat > "$ROOTFS/etc/issue" <<'EOF'
AgOS M1
Kernel \r on \m (\l)

EOF
cat > "$ROOTFS/etc/agos-release" <<EOF
NAME=AgOS
MILESTONE=M1
VERSION=пробная 0.3.1
ROOT_UUID=$ROOT_UUID
EOF
cat > "$ROOTFS/etc/fstab" <<EOF
UUID=$ROOT_UUID / ext4 rw,relatime 0 1
EOF
printf '%s\n' 'features="base ext4 scsi usb virtio"' > "$ROOTFS/etc/mkinitfs/mkinitfs.conf"
# Последовательная консоль нужна только проверке в QEMU. На обычном ПК порта
# может не быть, и getty перезапускался бы без конца.
sed -i '/ttyS0::respawn/d' "$ROOTFS/etc/inittab"
echo 'ttyS0::respawn:/usr/sbin/agos-serial' >> "$ROOTFS/etc/inittab"
install -m 0755 build/files/agos-serial "$ROOTFS/usr/sbin/agos-serial"
install -m 0755 build/files/agos-protect-disks "$ROOTFS/etc/init.d/agos-protect-disks"
# Windows хранит в часах ПК местное время. Читаем его и никогда не пишем.
cat > "$ROOTFS/etc/conf.d/hwclock" <<'EOF'
clock="local"
clock_hctosys="YES"
clock_systohc="NO"
EOF
if [ -f "$ROOTFS/etc/securetty" ] && ! grep -qx ttyS0 "$ROOTFS/etc/securetty"; then
	echo ttyS0 >> "$ROOTFS/etc/securetty"
fi
# Пустой пароль root: войти можно только с клавиатуры этого ПК, ssh в образе
# нет. Закроется на следующих вехах.
sed -i 's/^root:[^:]*:/root::/' "$ROOTFS/etc/shadow"

cat > "$ROOTFS/etc/motd" <<'EOF'
AgOS, пробная версия. Экран: Ctrl+Alt+F1. Выключить: poweroff
EOF

echo "agos: экран"
build/shell.sh
install -m 0755 "$TOOL/shell/target/release/agos-shell" "$ROOTFS/usr/bin/agos-shell"
install -D -m 0755 build/files/agos-session "$ROOTFS/usr/sbin/agos-session"
install -D -m 0755 build/files/agos-desktop "$ROOTFS/usr/libexec/agos-desktop"
install -D -m 0644 build/files/labwc/rc.xml "$ROOTFS/etc/agos/labwc/rc.xml"
# Без единого шрифта в системе labwc не запускается.
install -D -m 0644 -t "$ROOTFS/usr/share/fonts/inter" shell/fonts/*.ttf
install -D -m 0644 shell/fonts/Inter-LICENSE.txt "$ROOTFS/usr/share/licenses/inter/LICENSE.txt"
sed -i 's|^tty1::respawn:.*|tty1::respawn:/usr/sbin/agos-session|' "$ROOTFS/etc/inittab"
grep -q agos-session "$ROOTFS/etc/inittab" || die "в inittab нет tty1"
chroot "$ROOTFS" /usr/sbin/adduser -D -u 1000 agos
for group in seat video input; do
	chroot "$ROOTFS" /usr/sbin/addgroup agos "$group"
done
mkdir -p "$ROOTFS/etc/doas.d" "$ROOTFS/etc/NetworkManager/conf.d"
cat > "$ROOTFS/etc/doas.d/agos.conf" <<'EOF'
permit nopass agos as root cmd /sbin/poweroff args
permit nopass agos as root cmd /sbin/reboot args
EOF
chmod 0600 "$ROOTFS/etc/doas.d/agos.conf"
# Один человек, один сеанс: polkit пока не нужен.
cat > "$ROOTFS/etc/NetworkManager/conf.d/agos.conf" <<'EOF'
[main]
auth-polkit=false
plugins=keyfile
EOF

build/voice.sh
build/ai.sh

add_svc() {
	level="$1"
	name="$2"
	if [ ! -e "$ROOTFS/etc/init.d/$name" ]; then
		die "нет службы $name"
	fi
	chroot "$ROOTFS" /sbin/rc-update add "$name" "$level"
}

echo "agos: службы OpenRC"
add_svc sysinit devfs
add_svc sysinit dmesg
add_svc sysinit udev
add_svc sysinit udev-trigger
add_svc sysinit udev-settle
add_svc boot hwclock
add_svc boot modules
add_svc boot sysctl
add_svc boot hostname
add_svc boot bootmisc
add_svc boot syslog
add_svc boot agos-protect-disks
add_svc default dbus
add_svc default networkmanager
add_svc default seatd
add_svc default agos-stt
add_svc default agos-voice
add_svc default agos-llm
add_svc default agos-agent
add_svc shutdown mount-ro
add_svc shutdown killprocs
add_svc shutdown savecache
if [ -e "$ROOTFS/etc/init.d/networking" ]; then
	chroot "$ROOTFS" /sbin/rc-update del networking boot || true
	chroot "$ROOTFS" /sbin/rc-update del networking default || true
fi

set -- "$ROOTFS"/lib/modules/*
kver=$(basename "$1")
[ -d "$1" ] || die "нет модулей ядра"
echo "agos: initramfs $kver"
chroot "$ROOTFS" /sbin/depmod "$kver"
# Штатный init сдаётся, если флешка появилась не сразу. Вставляем ожидание после
# его поиска корня; изменится init в Alpine, сборка остановится.
init=/usr/share/mkinitfs/initramfs-init
after='^\t\t"\$KOPT_root"$'
[ "$(grep -cP "$after" "$ROOTFS$init")" = 1 ] || die "init из mkinitfs изменился, проверьте build/files/wait-root.sh"
[ -e "$ROOTFS/usr/bin/timeout" ] && [ -e "$ROOTFS/sbin/findfs" ] || die "в busybox нет timeout или findfs"
line=$(grep -nP "$after" "$ROOTFS$init" | cut -d: -f1)
sed "${line}r build/files/wait-root.sh" "$ROOTFS$init" > "$ROOTFS/tmp/agos-init"
chroot "$ROOTFS" /sbin/mkinitfs -i /tmp/agos-init -o /boot/initramfs-lts "$kver"
rm "$ROOTFS/tmp/agos-init"
# mkinitfs пропускает отсутствующее молча, а без этого нет ни флешки, ни клавиатуры.
tool_sh "zcat /work/rootfs/boot/initramfs-lts | cpio -t" > "$WORK/initramfs.txt" 2>/dev/null
for module in usb-storage usbhid hid-generic xhci-pci ext4; do
	grep -q "/$module\.ko" "$WORK/initramfs.txt" || grep -q "/$module\.ko" "$1/modules.builtin" || die "в initramfs нет $module"
done
[ -f "$ROOTFS/boot/vmlinuz-lts" ] || die "нет vmlinuz-lts"
[ -f "$ROOTFS/boot/initramfs-lts" ] || die "нет initramfs-lts"
[ -f "$ROOTFS/usr/lib/systemd/boot/efi/systemd-bootx64.efi" ] || die "нет systemd-bootx64.efi"

echo "agos: таблица GPT"
truncate -s 6G "$IMG"
cp build/gpt.sfdisk "$WORK/gpt.sfdisk"
tool_sh "sfdisk /work/agos.img < /work/gpt.sfdisk"
tool_sh "sfdisk -d /work/agos.img" > "$AGOS_ROOT/.build/sfdisk.txt"

python3 - "$AGOS_ROOT/.build/sfdisk.txt" "$AGOS_ROOT/.build/parts.env" <<'PY'
import sys
from pathlib import Path
text = Path(sys.argv[1]).read_text()
rows = []
for line in text.splitlines():
    if "start=" not in line or "size=" not in line:
        continue
    parts = {}
    for piece in line.split(":", 1)[1].split(","):
        if "=" not in piece:
            continue
        key, value = piece.split("=", 1)
        parts[key.strip()] = value.strip()
    rows.append((int(parts["start"]), int(parts["size"])))
if len(rows) != 2:
    raise SystemExit(f"ожидались 2 раздела, получили {len(rows)}")
Path(sys.argv[2]).write_text(
    f"ESP_START={rows[0][0]}\nESP_SECTORS={rows[0][1]}\n"
    f"ROOT_START={rows[1][0]}\nROOT_SECTORS={rows[1][1]}\n"
)
PY
# shellcheck source=/dev/null
. "$AGOS_ROOT/.build/parts.env"

echo "agos: ESP"
esp_img="$WORK/esp.img"
rm -f "$esp_img"
truncate -s $((ESP_SECTORS * 512)) "$esp_img"
tool_sh "mkfs.vfat -F 32 -n ESP /work/esp.img"
mkdir -p "$ESP_TREE/EFI/BOOT" "$ESP_TREE/EFI/systemd" "$ESP_TREE/loader/entries"
cp "$ROOTFS/usr/lib/systemd/boot/efi/systemd-bootx64.efi" "$ESP_TREE/EFI/BOOT/BOOTX64.EFI"
cp "$ROOTFS/usr/lib/systemd/boot/efi/systemd-bootx64.efi" "$ESP_TREE/EFI/systemd/systemd-bootx64.efi"
cp "$ROOTFS/boot/vmlinuz-lts" "$ESP_TREE/vmlinuz-lts"
cp "$ROOTFS/boot/initramfs-lts" "$ESP_TREE/initramfs-lts"
cat > "$ESP_TREE/loader/loader.conf" <<'EOF'
default agos.conf
timeout 1
editor no
EOF
cat > "$ESP_TREE/loader/entries/agos.conf" <<EOF
title AgOS
linux /vmlinuz-lts
initrd /initramfs-lts
options root=UUID=$ROOT_UUID rw rootfstype=ext4 modules=sd-mod,usb-storage,ext4 console=ttyS0,115200 console=tty0
EOF
tool_sh "cd /work/esp-tree && mcopy -s -i /work/esp.img EFI loader vmlinuz-lts initramfs-lts ::/"

echo "agos: корень ext4"
root_img="$WORK/root.img"
rm -f "$root_img"
blocks=$((ROOT_SECTORS * 512 / 4096))
mke2fs -t ext4 -b 4096 -d "$ROOTFS" -L agos-root -U "$ROOT_UUID" -F "$root_img" "$blocks"
got=$(stat -c %s "$root_img")
want=$((ROOT_SECTORS * 512))
[ "$got" = "$want" ] || die "размер корня $got, раздел $want"

echo "agos: сборка диска"
dd if="$esp_img" of="$IMG" bs=512 seek="$ESP_START" conv=notrunc,sparse status=none
dd if="$root_img" of="$IMG" bs=512 seek="$ROOT_START" conv=notrunc,sparse status=none

mv -f "$IMG" "$OUT/agos.img"
rm -rf "$WORK/packages" "$esp_img" "$root_img"

echo "agos: образ $OUT/agos.img"
ls -lh "$OUT/agos.img"
