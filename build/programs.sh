#!/bin/bash
# Терминал и установка программ Linux (ADR 0037). Вызывается из build/image.sh, когда экран уже собран.
# tests/program_inside.sh зовёт её для пробного корня, без окна «Программы».
set -euo pipefail
cd "$(dirname "$0")/.."

TOOL=.build/alpine
ROOTFS=${ROOTFS:-$TOOL/work/rootfs}

install -D -m 0755 programs/agos-program "$ROOTFS/usr/sbin/agos-program"
install -D -m 0755 programs/agos-ubuntu "$ROOTFS/usr/sbin/agos-ubuntu"
install -D -m 0755 programs/agos-terminal "$ROOTFS/usr/bin/agos-terminal"
install -D -m 0644 programs/programs.tsv "$ROOTFS/usr/share/agos/programs.tsv"
install -D -m 0644 programs/profile.sh "$ROOTFS/etc/profile.d/agos.sh"
install -D -m 0600 programs/doas.conf "$ROOTFS/etc/doas.d/agos.conf"
install -D -m 0644 -t "$ROOTFS/usr/share/applications" programs/desktop/*.desktop
[ -n "${NO_WINDOW:-}" ] || install -m 0755 "$TOOL/shell/target/release/agos-programs" "$ROOTFS/usr/bin/agos-programs"
# Ядро работает с раздела загрузчика, а его модули лежат в системе. Без закрепления `apk upgrade`
# заменил бы модули, и работающее ядро осталось бы без драйверов.
kernel=$(awk '$1 == "linux-lts" { print $2 }' packages.lock)
[ -n "$kernel" ] || { echo "agos: в packages.lock нет linux-lts" >&2; exit 1; }
sed -i "s/^linux-lts\$/linux-lts=$kernel/" "$ROOTFS/etc/apk/world"
