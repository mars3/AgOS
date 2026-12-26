#!/bin/sh
# agos-disks на двух поддельных разделах. Нужны root и /dev/loop*.
set -eu
cd "$(dirname "$0")/.."
T=$(mktemp -d)
mkdir -p "$T/sys/block/sda/sda1" "$T/sys/block/sda/sda2" "$T/sys/block/sdb/sdb1" "$T/dev" "$T/media" "$T/run"
echo 8:17 | tee "$T/run/agos-system" > "$T/sys/block/sdb/sdb1/dev"
echo 8:1 > "$T/sys/block/sda/sda1/dev"
echo 8:2 > "$T/sys/block/sda/sda2/dev"
for d in sda sda/sda1 sda/sda2 sdb sdb/sdb1; do echo 200000000 > "$T/sys/block/$d/size"; done
truncate -s 30M "$T/home.img"
mkfs.ext4 -q -L Дом "$T/home.img"
printf 'abc-FVE-FS-xxxxx' > "$T/lock.img"
truncate -s 1M "$T/lock.img"
home=$(losetup -f --show "$T/home.img")
lock=$(losetup -f --show "$T/lock.img")
trap 'umount "$T/media/sda1" 2>/dev/null || true; losetup -d "$home" "$lock"; rm -rf "$T"' EXIT
ln -s "$home" "$T/dev/sda1"
ln -s "$lock" "$T/dev/sda2"
ln -s "$home" "$T/dev/sda"
disks() { AGOS_SYS=$T/sys AGOS_DEV=$T/dev AGOS_MEDIA=$T/media AGOS_RUN=$T/run sh build/files/agos-disks "$@" | tee "$T/said"; }
disks
grep -q 'sda1, 102 ГБ, «Дом»: .*/media/sda1, только чтение' "$T/said"
grep -q 'sda2.*BitLocker' "$T/said"
if grep -q sdb "$T/said"; then echo "ОШИБКА: показан диск самой AgOS"; exit 1; fi
if touch "$T/media/sda1/x" 2>/dev/null; then echo "ОШИБКА: диск открыт для записи"; exit 1; fi
disks write
touch "$T/media/sda1/x"
disks
if touch "$T/media/sda1/y" 2>/dev/null; then echo "ОШИБКА: запись осталась открыта"; exit 1; fi
disks off
[ -z "$(ls "$T/media")" ]
echo "agos-disks: хорошо"
