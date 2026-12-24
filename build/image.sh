#!/bin/bash
# Образ M2: GPT, слоты squashfs A и B, пустой раздел данных, initramfs.
# LUKS и btrfs создаёт первая загрузка. Пароль в образ не пишется.
# На этой машине нет dm-mod, открыть LUKS при сборке всё равно нечем.
set -euo pipefail

AGOS_ROOT=$(cd "$(dirname "$0")/.." && pwd)
cd "$AGOS_ROOT"
# shellcheck source=build/common.sh
. build/common.sh

TOOL="$AGOS_ROOT/.build/alpine"
STAGE="$AGOS_ROOT/.build/stage"
ROOTFS="$STAGE/rootfs"
CACHE="$AGOS_ROOT/.packages"
ESP_TREE="$STAGE/esp-tree"
OUT="$AGOS_ROOT/build/out"
IMG="$OUT/agos.img"
SOURCE_DATE_EPOCH="${SOURCE_DATE_EPOCH:-1766534400}"
export SOURCE_DATE_EPOCH

LUKS_UUID="a605da7a-1111-4250-8000-0000000000d2"
PART_ESP="a605da7a-1111-4250-8000-0000000000e1"
PART_A="a605da7a-1111-4250-8000-00000000000a"
PART_B="a605da7a-1111-4250-8000-00000000000b"
PART_DATA="a605da7a-1111-4250-8000-00000000000d"
LUKS_TYPE="CA7D7CCB-63ED-4C53-861C-1742536059CC"

mkdir -p "$CACHE" "$OUT"
ensure_toolroot "$TOOL"
bind_work "$TOOL"
prepare_tool_devs "$TOOL"

echo "agos: инструменты сборки"
tool_sh "apk add --no-cache sfdisk dosfstools mtools squashfs-tools" || true
tool_sh "apk info -e sfdisk dosfstools mtools squashfs-tools" >/dev/null

echo "agos: корень пакетов из packages.lock"
install_locked_root "$AGOS_ROOT/packages.lock"
for pkg in alpine-base linux-lts systemd-boot cryptsetup btrfs-progs blkid; do
	tool_sh "apk --root /work/stage/rootfs info -e $pkg" >/dev/null || die "не встал пакет $pkg"
done

chroot "$ROOTFS" /bin/busybox --install -s
if [ -x "$ROOTFS/bin/bbsuid" ]; then
	chroot "$ROOTFS" /bin/bbsuid --install || true
fi

mkdir -p "$ROOTFS/etc/apk/keys"
cp "$TOOL/etc/apk/keys/"*.pub "$ROOTFS/etc/apk/keys/"
cp build/repositories "$ROOTFS/etc/apk/repositories"
printf '%s\n' agos > "$ROOTFS/etc/hostname"
cat > "$ROOTFS/etc/issue" <<'EOF'
AgOS M2
Kernel \r on \m (\l)

EOF
cat > "$ROOTFS/etc/agos-release" <<EOF
NAME=AgOS
MILESTONE=M2
LUKS_UUID=$LUKS_UUID
EOF
cat > "$ROOTFS/etc/fstab" <<'EOF'
/dev/mapper/agos-data /home btrfs defaults,subvol=@home 0 0
/dev/mapper/agos-data /var btrfs defaults,subvol=@var 0 0
/dev/mapper/agos-data /var/agos/models btrfs defaults,subvol=@models 0 0
tmpfs /tmp tmpfs nosuid,nodev,mode=1777 0 0
EOF
printf '%s\n' 'features="base virtio btrfs squashfs agos"' > "$ROOTFS/etc/mkinitfs/mkinitfs.conf"
sed -i 's/^#ttyS0::respawn/ttyS0::respawn/' "$ROOTFS/etc/inittab"
sed -i '/openrc default/a ::wait:/usr/lib/agos/m2-mark' "$ROOTFS/etc/inittab"
if [ -f "$ROOTFS/etc/securetty" ] && ! grep -qx ttyS0 "$ROOTFS/etc/securetty"; then
	echo ttyS0 >> "$ROOTFS/etc/securetty"
fi

python3 - "$ROOTFS/etc/shadow" <<'PY'
import sys
from pathlib import Path
path = Path(sys.argv[1])
rows = []
for line in path.read_text(encoding="utf-8").splitlines():
    fields = line.split(":")
    if fields and fields[0] == "root":
        fields[1] = "!"
        line = ":".join(fields)
    rows.append(line)
path.write_text("\n".join(rows) + "\n", encoding="utf-8")
PY
grep -q '^root:!:' "$ROOTFS/etc/shadow" || die "пароль root остался в слоте"

install -D -m 0755 image/initramfs/init "$ROOTFS/usr/share/agos/initramfs-init"
install -D -m 0755 image/m2-mark "$ROOTFS/usr/lib/agos/m2-mark"
install -D -m 0644 image/mkinitfs/agos.files "$ROOTFS/etc/mkinitfs/features.d/agos.files"
install -D -m 0644 image/mkinitfs/agos.modules "$ROOTFS/etc/mkinitfs/features.d/agos.modules"
[ -x "$ROOTFS/sbin/mkfs.btrfs" ] || die "нет mkfs.btrfs"
[ -x "$ROOTFS/sbin/cryptsetup" ] || die "нет cryptsetup"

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
add_svc default localmount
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
chroot "$ROOTFS" /sbin/mkinitfs \
	-i /usr/share/agos/initramfs-init \
	-F "base virtio btrfs squashfs agos" \
	-o /boot/initramfs-lts "$kver"
[ -f "$ROOTFS/boot/vmlinuz-lts" ] || die "нет vmlinuz-lts"
[ -f "$ROOTFS/boot/initramfs-lts" ] || die "нет initramfs-lts"
[ -f "$ROOTFS/usr/lib/systemd/boot/efi/systemd-bootx64.efi" ] || die "нет systemd-bootx64.efi"
init_list=$(tool_sh "gzip -dc /work/stage/rootfs/boot/initramfs-lts | cpio -t")
for needle in sbin/cryptsetup sbin/mkfs.btrfs sbin/btrfs dm-crypt overlay vfat nls_ascii; do
	printf '%s\n' "$init_list" | grep -q "$needle" || die "в initramfs нет $needle"
done

echo "agos: squashfs"
slot="$STAGE/slot.img"
rm -f "$slot"
tool_sh "env -u SOURCE_DATE_EPOCH mksquashfs /work/stage/rootfs /work/stage/slot.img -comp zstd -Xcompression-level 15 -noappend -all-root -no-xattrs -mkfs-time $SOURCE_DATE_EPOCH"
if ! tool_sh "unsquashfs -l /work/stage/slot.img" | grep -F 'etc/agos-release' >/dev/null; then
	die "в слоте нет agos-release"
fi
slot_bytes=$(stat -c %s "$slot")
[ "$slot_bytes" -lt $((4 * 1024 * 1024 * 1024)) ] || die "squashfs больше 4 ГиБ"

echo "agos: таблица GPT"
rm -f "$IMG"
truncate -s 32G "$IMG"
cat > "$AGOS_ROOT/build/gpt.sfdisk" <<'EOF'
label: gpt
size=512MiB, type=U, bootable
size=4GiB, type=L
size=4GiB, type=L
type=L
EOF
tool_sh "sfdisk /work/build/out/agos.img < /work/build/gpt.sfdisk"
tool_sh "sfdisk --part-label /work/build/out/agos.img 1 ESP"
tool_sh "sfdisk --part-label /work/build/out/agos.img 2 agos-a"
tool_sh "sfdisk --part-label /work/build/out/agos.img 3 agos-b"
tool_sh "sfdisk --part-label /work/build/out/agos.img 4 agos-data"
tool_sh "sfdisk --part-type /work/build/out/agos.img 4 $LUKS_TYPE"
tool_sh "sfdisk --part-uuid /work/build/out/agos.img 1 $PART_ESP"
tool_sh "sfdisk --part-uuid /work/build/out/agos.img 2 $PART_A"
tool_sh "sfdisk --part-uuid /work/build/out/agos.img 3 $PART_B"
tool_sh "sfdisk --part-uuid /work/build/out/agos.img 4 $PART_DATA"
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
        parts[key.strip()] = value.strip().strip('"')
    rows.append((int(parts["start"]), int(parts["size"]), parts.get("name", "")))
if len(rows) != 4:
    raise SystemExit(f"ожидались 4 раздела, получили {len(rows)}: {rows}")
names = [row[2] for row in rows]
if names != ["ESP", "agos-a", "agos-b", "agos-data"]:
    raise SystemExit(f"имена разделов {names}")
Path(sys.argv[2]).write_text(
    f"ESP_START={rows[0][0]}\nESP_SECTORS={rows[0][1]}\n"
    f"A_START={rows[1][0]}\nA_SECTORS={rows[1][1]}\n"
    f"B_START={rows[2][0]}\nB_SECTORS={rows[2][1]}\n"
    f"DATA_START={rows[3][0]}\nDATA_SECTORS={rows[3][1]}\n"
)
PY
# shellcheck source=/dev/null
. "$AGOS_ROOT/.build/parts.env"

echo "agos: ESP"
esp_img="$STAGE/esp.img"
rm -rf "$ESP_TREE"
rm -f "$esp_img"
truncate -s $((ESP_SECTORS * 512)) "$esp_img"
tool_sh "mkfs.vfat -F 32 -n ESP /work/stage/esp.img"
mkdir -p "$ESP_TREE/EFI/BOOT" "$ESP_TREE/EFI/systemd" "$ESP_TREE/loader/entries" "$ESP_TREE/a" "$ESP_TREE/b"
cp "$ROOTFS/usr/lib/systemd/boot/efi/systemd-bootx64.efi" "$ESP_TREE/EFI/BOOT/BOOTX64.EFI"
cp "$ROOTFS/usr/lib/systemd/boot/efi/systemd-bootx64.efi" "$ESP_TREE/EFI/systemd/systemd-bootx64.efi"
cp "$ROOTFS/boot/vmlinuz-lts" "$ESP_TREE/a/vmlinuz"
cp "$ROOTFS/boot/initramfs-lts" "$ESP_TREE/a/initramfs"
cp "$ROOTFS/boot/vmlinuz-lts" "$ESP_TREE/b/vmlinuz"
cp "$ROOTFS/boot/initramfs-lts" "$ESP_TREE/b/initramfs"
sha_of() { sha256sum "$1" | awk '{ print $1; exit }'; }
opts_a="agos.vmlinuz_sha256=$(sha_of "$ESP_TREE/a/vmlinuz") agos.initrd_sha256=$(sha_of "$ESP_TREE/a/initramfs") console=tty0 console=ttyS0,115200"
opts_b="agos.vmlinuz_sha256=$(sha_of "$ESP_TREE/b/vmlinuz") agos.initrd_sha256=$(sha_of "$ESP_TREE/b/initramfs") console=tty0 console=ttyS0,115200"
# Счётчик — в имени файла: agos-a+2.conf значит две попытки. Успех снимает
# суффикс (это M7). Пока отметки нет, загрузчик сам уменьшает счётчик.
# version: A выше safe, safe выше B, поэтому без обновления сам стартует A,
# а после двух неудач — безопасный режим. B остаётся в меню.
# Безопасный режим грузит ядро копии A: отдельного третьего ядра нет.
cat > "$ESP_TREE/loader/loader.conf" <<'EOF'
timeout 1
editor no
EOF
cat > "$ESP_TREE/loader/entries/agos-a+2.conf" <<EOF
title AgOS A
sort-key agos
version 3
linux /a/vmlinuz
initrd /a/initramfs
options agos.slot=a ${opts_a}
EOF
cat > "$ESP_TREE/loader/entries/agos-b.conf" <<EOF
title AgOS B
sort-key agos
version 1
linux /b/vmlinuz
initrd /b/initramfs
options agos.slot=b ${opts_b}
EOF
cat > "$ESP_TREE/loader/entries/agos-safe.conf" <<EOF
title AgOS safe
sort-key agos
version 2
linux /a/vmlinuz
initrd /a/initramfs
options agos.slot=safe ${opts_a}
EOF
grep -q 'linux /a/vmlinuz' "$ESP_TREE/loader/entries/agos-a+2.conf"
grep -q 'linux /b/vmlinuz' "$ESP_TREE/loader/entries/agos-b.conf"
grep -q 'linux /a/vmlinuz' "$ESP_TREE/loader/entries/agos-safe.conf"
tool_sh "cd /work/stage/esp-tree && mcopy -s -i /work/stage/esp.img EFI loader a b ::/"

echo "agos: сборка диска"
dd if="$esp_img" of="$IMG" bs=512 seek="$ESP_START" conv=notrunc,sparse status=none
dd if="$slot" of="$IMG" bs=512 seek="$A_START" conv=notrunc,sparse status=none
dd if="$slot" of="$IMG" bs=512 seek="$B_START" conv=notrunc,sparse status=none
dd if="$IMG" bs=512 skip="$DATA_START" count=1 status=none | python3 -c 'import sys; sys.exit(0 if sys.stdin.buffer.read()==bytes(512) else 1)' \
	|| die "раздел данных в образе не пустой"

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
	tool_sh "apk fetch --output /work/packages --repositories-file /work/build/repositories $missing"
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
