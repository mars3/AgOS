#!/bin/bash
# Загружаемый образ: GPT, ESP и две одинаковые копии системы, agos-a и agos-b,
# и agos-models с моделями, которые первый запуск перенесёт к данным.
# Раздела данных в образе нет: общий ключ на всех был бы не шифрованием.
# Его создаёт image/init при первом запуске, на диске человека.
# Разделы не монтируются: на этой машине ядро не даёт mount блочного
# устройства. Файловые системы собираются в файлы и вкладываются в GPT.
set -euo pipefail

AGOS_ROOT=$(cd "$(dirname "$0")/.." && pwd)
cd "$AGOS_ROOT"
# shellcheck source=build/common.sh
. build/common.sh
# shellcheck source=build/esp.sh
. build/esp.sh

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
tool_sh "apk add --no-cache sfdisk dosfstools squashfs-tools mtools" || true
tool_sh "apk info -e sfdisk dosfstools squashfs-tools mtools" >/dev/null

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
for pkg in alpine-base linux-lts systemd-boot cryptsetup btrfs-progs sfdisk kbd; do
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
# Своё имя должно находиться без сети: браузер при запуске спрашивает его дважды
# и без этой строки ждал ответа до десяти секунд.
printf '%s\n' '127.0.0.1 agos localhost localhost.localdomain' '::1 agos localhost localhost.localdomain' > "$ROOTFS/etc/hosts"
cat > "$ROOTFS/etc/issue" <<'EOF'
AgOS
Kernel \r on \m (\l)

EOF
cat > "$ROOTFS/etc/agos-release" <<EOF
NAME=AgOS
MILESTONE=M4
VERSION=пробная 0.8
EOF
cat > "$ROOTFS/etc/fstab" <<EOF
# Всё подключает image/init: корень, /etc, /var, /home и /tmp.
EOF
printf '%s\n' 'features="base squashfs btrfs cryptsetup ata mmc nvme scsi usb vfat virtio agos"' > "$ROOTFS/etc/mkinitfs/mkinitfs.conf"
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
# Пароль root задаётся на устройстве при первом запуске, см. image/init.
sed -i 's/^root:[^:]*:/root:!:/' "$ROOTFS/etc/shadow"
install -m 0644 image/agos.files image/agos.modules "$ROOTFS/etc/mkinitfs/features.d/"
install -D -m 0755 image/init "$ROOTFS/usr/share/agos/init"
install -m 0644 image/boot.sh "$ROOTFS/usr/share/agos/boot.sh"
install -m 0755 build/files/agos-health-check "$ROOTFS/usr/sbin/agos-health-check"
install -m 0755 build/files/agos-health "$ROOTFS/etc/init.d/agos-health"
for size in 16 32; do
	zcat "$ROOTFS/usr/share/consolefonts/latarcyrheb-sun$size.psfu.gz" > "$ROOTFS/usr/share/agos/console$size.psfu"
done
mkdir -p "$ROOTFS/var/agos/etc-upper" "$ROOTFS/var/agos/etc-work" "$ROOTFS/var/agos/models"
chmod 0700 "$ROOTFS/var/agos/etc-work"
# Пакет dbus создаёт номер машины уже при установке, и он был бы общим на все
# образы. Свой номер служба dbus сделает при первом запуске.
rm -f "$ROOTFS/etc/machine-id" "$ROOTFS/var/lib/dbus/machine-id"

cat > "$ROOTFS/etc/motd" <<'EOF'
AgOS, пробная версия. Экран: Ctrl+Alt+F1. Выключить: poweroff
Вернуть заводскую систему, если сломалась: agos-program reset
EOF

echo "agos: экран"
build/shell.sh
build/quickshell.sh
sed -i 's|^tty1::respawn:.*|tty1::respawn:/usr/sbin/agos-session|' "$ROOTFS/etc/inittab"
grep -q agos-session "$ROOTFS/etc/inittab" || die "в inittab нет tty1"
build/screen.sh
mkdir -p "$ROOTFS/etc/NetworkManager/conf.d"
# Один человек, один сеанс: polkit пока не нужен.
cat > "$ROOTFS/etc/NetworkManager/conf.d/agos.conf" <<'EOF'
[main]
auth-polkit=false
plugins=keyfile
EOF
install -m 0644 wifi/networkmanager.conf "$ROOTFS/etc/NetworkManager/conf.d/agos-wifi.conf"
install -D -m 0755 wifi/agos-wifi "$ROOTFS/usr/libexec/agos-wifi"
install -m 0755 wifi/agos-wifi.openrc "$ROOTFS/etc/init.d/agos-wifi"

build/voice.sh
build/tts.sh
build/control.sh
build/update.sh
build/cloud.sh
build/ai.sh
build/filemanager.sh
build/browser.sh
build/openers.sh
build/office.sh
build/programs.sh
build/kernel.sh
build/gpu.sh
build/memory.sh
build/device.sh

echo "agos: что читать в память заранее"
chroot "$ROOTFS" /bin/sh < build/files/agos-warm-list > "$ROOTFS/usr/share/agos/warm"
grep -q /libxul.so "$ROOTFS/usr/share/agos/warm" || die "в списке для agos-warm нет браузера"
wc -l "$ROOTFS/usr/share/agos/warm"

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
add_svc sysinit agos-hwquirks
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
add_svc boot agos-sound
add_svc boot agos-gpu
add_svc boot agos-hwprobe
add_svc boot agos-memory
add_svc default agos-oom
add_svc boot agos-wifi
add_svc boot agos-migrate
# В boot, а не default: безопасный режим убирает службы agos из default.
add_svc boot agos-firewall
add_svc default dbus
add_svc default networkmanager
add_svc default seatd
add_svc default agos-stt
add_svc default agos-voice
add_svc default agos-tts
add_svc default agos-llm
add_svc default agos-models
add_svc default agos-learn
add_svc default agos-journal
add_svc default agos-root
add_svc default agos-broker
add_svc default agos-keys
add_svc default agos-search
add_svc default agos-tools
add_svc default agos-pilot
add_svc default agos-trust
add_svc default agos-cloud
add_svc default agos-agent
# agos-share и agos-borrow запускает agos-device, когда человек их включил.
add_svc default agos-link
add_svc default agos-share
add_svc default agos-borrow
add_svc default agos-warm
add_svc default agos-health
add_svc shutdown mount-ro
add_svc shutdown killprocs
if [ -e "$ROOTFS/etc/init.d/networking" ]; then
	chroot "$ROOTFS" /sbin/rc-update del networking boot || true
	chroot "$ROOTFS" /sbin/rc-update del networking default || true
fi

set -- "$ROOTFS"/lib/modules/*
kver=$(basename "$1")
[ -d "$1" ] || die "нет модулей ядра"
echo "agos: initramfs $kver"
chroot "$ROOTFS" /sbin/depmod "$kver"
chroot "$ROOTFS" /sbin/mkinitfs -i /usr/share/agos/init -o /boot/initramfs-lts "$kver"
[ -f "$ROOTFS/boot/vmlinuz-lts" ] || die "нет vmlinuz-lts"
[ -f "$ROOTFS/boot/initramfs-lts" ] || die "нет initramfs-lts"
# Пропавший файл mkinitfs пропускает молча, а без него система не откроет диск.
tool_sh "zcat /work/rootfs/boot/initramfs-lts | cpio -t" > "$WORK/initramfs.txt" 2>/dev/null
for file in cryptsetup sfdisk btrfs mkfs.btrfs setfont console16.psfu console32.psfu dm-crypt.ko.gz btrfs.ko.gz \
	squashfs.ko.gz overlay.ko.gz usbhid.ko.gz hid-asus.ko.gz usb-storage.ko.gz vfat.ko.gz boot.sh; do
	grep -q "/$file\$" "$WORK/initramfs.txt" || die "в initramfs нет $file"
done
check_initramfs "$WORK/initramfs.txt"
[ -f "$ROOTFS/usr/lib/systemd/boot/efi/systemd-bootx64.efi" ] || die "нет systemd-bootx64.efi"

echo "agos: таблица GPT"
truncate -s 10754M "$IMG"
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
if len(rows) != 4:
    raise SystemExit(f"ожидались 4 раздела, получили {len(rows)}")
Path(sys.argv[2]).write_text(
    f"ESP_START={rows[0][0]}\nESP_SECTORS={rows[0][1]}\n"
    f"A_START={rows[1][0]}\nB_START={rows[2][0]}\nSLOT_SECTORS={rows[1][1]}\n"
    f"MODELS_START={rows[3][0]}\nMODELS_SECTORS={rows[3][1]}\n"
)
PY
# shellcheck source=/dev/null
. "$AGOS_ROOT/.build/parts.env"

echo "agos: ESP"
esp_img="$WORK/esp.img"
rm -f "$esp_img"
truncate -s $((ESP_SECTORS * 512)) "$esp_img"
tool_sh "mkfs.vfat -F 32 -n ESP /work/esp.img"
# Ядро, initramfs и командная строка лежат порознь: счётчик попыток systemd-boot считает
# только записи linux и uki, а не efi (ADR 0063). UKI из build/esp.sh в образ не идёт.
mkdir -p "$ESP_TREE/EFI/BOOT" "$ESP_TREE/EFI/systemd" "$ESP_TREE/loader/entries"
cp "$ROOTFS/usr/lib/systemd/boot/efi/systemd-bootx64.efi" "$ESP_TREE/EFI/BOOT/BOOTX64.EFI"
cp "$ROOTFS/usr/lib/systemd/boot/efi/systemd-bootx64.efi" "$ESP_TREE/EFI/systemd/systemd-bootx64.efi"
cat > "$ESP_TREE/loader/loader.conf" <<'EOF'
timeout 3
editor no
auto-entries no
auto-firmware no
EOF
# Название латиницей: в шрифте прошивки кириллицы обычно нет. Порядок задаёт
# sort-key: A, B, безопасный режим. Запись без попыток загрузчик ставит в конец
# и сам выбирает первую. Строки default в loader.conf быть не должно: она
# выбирает запись и без попыток (ADR 0023).
for slot in a b; do
	mkdir -p "$ESP_TREE/agos-$slot"
	cp "$ROOTFS/boot/vmlinuz-lts" "$ROOTFS/boot/initramfs-lts" "$ESP_TREE/agos-$slot/"
	cat > "$ESP_TREE/loader/entries/agos-$slot+1.conf" <<EOF
title AgOS ${slot^^}
sort-key agos-$slot
linux /agos-$slot/vmlinuz-lts
initrd /agos-$slot/initramfs-lts
options agos.slot=$slot panic=10 console=ttyS0,115200 console=tty0
EOF
done
cat > "$ESP_TREE/loader/entries/agos-safe.conf" <<'EOF'
title AgOS Safe Mode
sort-key agos-safe
linux /agos-b/vmlinuz-lts
initrd /agos-b/initramfs-lts
options agos.slot=b agos.safe=1 panic=10 console=ttyS0,115200 console=tty0
EOF
tool_sh "cd /work/esp-tree && mcopy -s -i /work/esp.img EFI loader agos-a agos-b ::/"

echo "agos: модели"
models_img="$WORK/models.img"
truncate -s $((MODELS_SECTORS * 512)) "$models_img"
tool_sh "mkfs.vfat -F 32 -n MODELS /work/models.img && cd /work/models && mcopy -s -i /work/models.img * ::/"

# Номер сборки: на нём держится слой программ (ADR 0037). Другое содержимое, другой номер.
(cd "$ROOTFS" && find . -path ./boot -prune -o \( -type f -o -type l \) -printf '%p %m %s %l\n' | LC_ALL=C sort &&
	find . -path ./boot -prune -o -type f -print0 | LC_ALL=C sort -z | xargs -0 cat) | sha256sum | cut -c 1-16 > "$WORK/build-id"
install -m 0644 "$WORK/build-id" "$ROOTFS/usr/share/agos/build-id"

echo "agos: копия системы"
# Одно время у всех файлов: содержимое образа не зависит от минуты сборки.
# Ядро лежит на ESP, внутри копии /boot пуст.
tool_sh "mksquashfs /work/rootfs /work/system.img -comp zstd -noappend -no-progress -quiet \
	-mkfs-time $BUILD_EPOCH -all-time $BUILD_EPOCH -wildcards -e 'boot/*'"
system_img="$WORK/system.img"
[ "$(stat -c %s "$system_img")" -le $((SLOT_SECTORS * 512)) ] || die "система не помещается в раздел"
echo "agos: копия системы $(($(stat -c %s "$system_img") >> 20)) МиБ из $((SLOT_SECTORS >> 11))"
ls -lh "$system_img" "$ESP_TREE/agos-a"

echo "agos: сборка диска"
dd if="$esp_img" of="$IMG" bs=1M seek=$((ESP_START * 512)) oflag=seek_bytes conv=notrunc,sparse status=none
dd if="$models_img" of="$IMG" bs=1M seek=$((MODELS_START * 512)) oflag=seek_bytes conv=notrunc,sparse status=none
for start in "$A_START" "$B_START"; do
	dd if="$system_img" of="$IMG" bs=1M seek=$((start * 512)) oflag=seek_bytes conv=notrunc,sparse status=none
done

mv -f "$IMG" "$OUT/agos.img"
rm -rf "$WORK/packages" "$esp_img" "$system_img" "$models_img"

echo "agos: образ $OUT/agos.img"
ls -lh "$OUT/agos.img"
