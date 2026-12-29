#!/bin/bash
# agos-update и миграции данных (ADR 0047, 0048). Вызывается из build/image.sh.
set -euo pipefail

AGOS_ROOT=$(cd "$(dirname "$0")/.." && pwd)
cd "$AGOS_ROOT"
# shellcheck source=build/common.sh
. build/common.sh

TOOL="$AGOS_ROOT/.build/alpine"
ROOTFS="$TOOL/work/rootfs"

echo "agos: обновление"
tool_sh "apk add --no-cache cargo"
mkdir -p "$TOOL/update"
rm -rf "${TOOL:?}/update/src"
cp -r update/Cargo.toml update/Cargo.lock update/src "$TOOL/update/"
tool_sh "cd /update && CARGO_HOME=/shell/cargo cargo build --release --locked"
install -D -m 0755 "$TOOL/update/target/release/agos-update" "$ROOTFS/usr/sbin/agos-update"
# Откуда брать пакет. Файл root: другие источник сменить не могут.
mkdir -p "$ROOTFS/etc/agos"
printf '%s\n' '# Папка с пакетом обновления (ADR 0048).' 'source=/var/agos/update/package' > "$ROOTFS/etc/agos/update.conf"
chmod 0644 "$ROOTFS/etc/agos/update.conf"
# Сертификат приносит человек (keys/README.md). Без него обновление отказывает.
[ ! -f keys/agos-update.crt ] || install -D -m 0644 keys/agos-update.crt "$ROOTFS/usr/share/agos/agos-update.crt"

install -m 0755 build/files/agos-migrate "$ROOTFS/etc/init.d/agos-migrate"
install -m 0755 build/files/agos-migrate-run "$ROOTFS/usr/sbin/agos-migrate-run"
install -d -m 0755 "$ROOTFS/usr/share/agos/migrations"
for script in migrations/[0-9]*; do
	[ ! -f "$script" ] || install -m 0755 "$script" "$ROOTFS/usr/share/agos/migrations/"
done
