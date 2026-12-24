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
ROOTFS="$AGOS_ROOT/.build/rootfs"
CACHE="$AGOS_ROOT/.build/apk-cache"
ESP_TREE="$AGOS_ROOT/.build/esp-tree"
OUT="$AGOS_ROOT/build/out"
IMG="$OUT/agos.img"

mkdir -p "$CACHE" "$OUT"
ensure_toolroot "$TOOL"
bind_work "$TOOL"

echo "agos: инструменты сборки"
tool_sh "apk add --no-cache sfdisk dosfstools e2fsprogs mtools" || true
tool_sh "apk info -e sfdisk dosfstools e2fsprogs mtools" >/dev/null

echo "agos: корень пакетов"
rm -rf "$ROOTFS" "$ESP_TREE"
mkdir -p "$ROOTFS" "$ESP_TREE"

set +e
tool_sh "apk add --root /work/.build/rootfs --initdb \
	--keys-dir /etc/apk/keys \
	--repositories-file /work/build/repositories \
	--cache-dir /work/.build/apk-cache \
	\$(tr '\n' ' ' < /work/build/world)"
set -e
for pkg in alpine-base linux-lts systemd-boot e2fsprogs; do
	tool_sh "apk --root /work/.build/rootfs info -e $pkg" >/dev/null || die "не встал пакет $pkg"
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
ROOT_UUID=$ROOT_UUID
EOF
cat > "$ROOTFS/etc/fstab" <<EOF
UUID=$ROOT_UUID / ext4 rw,relatime 0 1
EOF
printf '%s\n' 'features="base ext4 virtio"' > "$ROOTFS/etc/mkinitfs/mkinitfs.conf"
sed -i 's/^#ttyS0::respawn/ttyS0::respawn/' "$ROOTFS/etc/inittab"
if [ -f "$ROOTFS/etc/securetty" ] && ! grep -qx ttyS0 "$ROOTFS/etc/securetty"; then
	echo ttyS0 >> "$ROOTFS/etc/securetty"
fi
# Пустой пароль root. Сети и ssh в этом образе нет. Закроется на следующих вехах.
sed -i 's/^root:[^:]*:/root::/' "$ROOTFS/etc/shadow"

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
add_svc sysinit mdev
add_svc sysinit hwdrivers
add_svc boot hwclock
add_svc boot modules
add_svc boot sysctl
add_svc boot hostname
add_svc boot bootmisc
add_svc boot syslog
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
chroot "$ROOTFS" /sbin/mkinitfs -o /boot/initramfs-lts "$kver"
[ -f "$ROOTFS/boot/vmlinuz-lts" ] || die "нет vmlinuz-lts"
[ -f "$ROOTFS/boot/initramfs-lts" ] || die "нет initramfs-lts"
[ -f "$ROOTFS/usr/lib/systemd/boot/efi/systemd-bootx64.efi" ] || die "нет systemd-bootx64.efi"

echo "agos: таблица GPT"
truncate -s 4G "$IMG"
cat > "$AGOS_ROOT/build/gpt.sfdisk" <<'EOF'
label: gpt
,512MiB,U,*
,,L
EOF
tool_sh "sfdisk /work/build/out/agos.img < /work/build/gpt.sfdisk"
tool_sh "sfdisk -d /work/build/out/agos.img" > "$AGOS_ROOT/.build/sfdisk.txt"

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
esp_img="$AGOS_ROOT/.build/esp.img"
rm -f "$esp_img"
truncate -s $((ESP_SECTORS * 512)) "$esp_img"
tool_sh "mkfs.vfat -F 32 -n ESP /work/.build/esp.img"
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
options root=UUID=$ROOT_UUID rw rootfstype=ext4 rootwait console=tty0 console=ttyS0,115200
EOF
tool_sh "cd /work/.build/esp-tree && mcopy -s -i /work/.build/esp.img EFI loader vmlinuz-lts initramfs-lts ::/"

echo "agos: корень ext4"
root_img="$AGOS_ROOT/.build/root.img"
rm -f "$root_img"
blocks=$((ROOT_SECTORS * 512 / 4096))
mke2fs -t ext4 -b 4096 -d "$ROOTFS" -L agos-root -U "$ROOT_UUID" -F "$root_img" "$blocks"
got=$(stat -c %s "$root_img")
want=$((ROOT_SECTORS * 512))
[ "$got" = "$want" ] || die "размер корня $got, раздел $want"

echo "agos: сборка диска"
dd if="$esp_img" of="$IMG" bs=512 seek="$ESP_START" conv=notrunc,sparse status=none
dd if="$root_img" of="$IMG" bs=512 seek="$ROOT_START" conv=notrunc,sparse status=none

# Метапакеты вроде alpine-base apk в кэш не кладёт. Добираем недостающие файлы.
missing=$(python3 - "$ROOTFS/lib/apk/db/installed" "$CACHE" <<'PY'
import sys
from pathlib import Path
db, cache = map(Path, sys.argv[1:])
pkgs = []
cur = {}
for line in db.read_text(encoding="utf-8", errors="replace").splitlines() + [""]:
    if not line.strip():
        if "P" in cur and "V" in cur:
            pkgs.append(f"{cur['P']}={cur['V']}")
        cur = {}
        continue
    if len(line) > 2 and line[1] == ":":
        cur[line[0]] = line[2:]
out = []
for spec in pkgs:
    name, ver = spec.split("=", 1)
    hits = list(cache.glob(f"{name}-{ver}*.apk"))
    if len(hits) != 1:
        out.append(spec)
print(" ".join(out))
PY
)
if [ -n "$missing" ]; then
	echo "agos: добор пакетов в кэш: $missing"
	# shellcheck disable=SC2086
	tool_sh "apk fetch --output /work/.build/apk-cache --repositories-file /work/build/repositories $missing"
fi

python3 - "$ROOTFS/lib/apk/db/installed" "$CACHE" "$AGOS_ROOT/packages.lock" <<'PY'
import hashlib
import sys
from pathlib import Path

db, cache, out = map(Path, sys.argv[1:])
pkgs = []
cur = {}
lines = db.read_text(encoding="utf-8", errors="replace").splitlines()
lines.append("")
for line in lines:
    if not line.strip():
        if "P" in cur and "V" in cur:
            pkgs.append((cur["P"], cur["V"]))
        cur = {}
        continue
    if len(line) > 2 and line[1] == ":":
        cur[line[0]] = line[2:]
missing = []
rows = []
for name, ver in sorted(pkgs):
    fn = cache / f"{name}-{ver}.apk"
    if not fn.is_file():
        hits = sorted(cache.glob(f"{name}-{ver}*.apk"))
        if len(hits) == 1:
            fn = hits[0]
        else:
            missing.append(f"{name}-{ver}")
            continue
    digest = hashlib.sha256(fn.read_bytes()).hexdigest()
    rows.append(f"{name} {ver} {digest}")
if missing:
    sys.stderr.write("нет apk в кэше:\n" + "\n".join(missing) + "\n")
    sys.exit(1)
text = "\n".join(
    [
        "# AgOS package lock",
        "# base: Alpine Linux v3.25 x86_64, minirootfs 3.25.1",
        "# minirootfs-sha256: b1382140c8e6c1b83d2aa7a1e2f1ea96d049110e9e75f79ea64af63ec0fa5a53",
        "# repositories:",
        "#   https://dl-cdn.alpinelinux.org/alpine/v3.25/main",
        "#   https://dl-cdn.alpinelinux.org/alpine/v3.25/community",
        "# columns: name version sha256",
        *rows,
        "",
    ]
)
previous = out.read_text(encoding="utf-8") if out.exists() else None
if previous is None:
    out.write_text(text, encoding="utf-8")
    print(f"lock: записан, пакетов {len(rows)}")
elif previous != text:
    sys.stderr.write("packages.lock не совпал с тем, что реально поставлено\n")
    out.with_suffix(".lock.new").write_text(text, encoding="utf-8")
    sys.exit(1)
else:
    print(f"lock: совпал, пакетов {len(rows)}")
PY

echo "agos: образ $IMG"
ls -lh "$IMG"
