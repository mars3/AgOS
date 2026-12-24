#!/bin/bash
# Новая блокировка: ставит свежие пакеты Alpine в пробный корень и записывает
# их версии и sha256 в packages.lock. Образ не собирает.
set -euo pipefail

AGOS_ROOT=$(cd "$(dirname "$0")/.." && pwd)
cd "$AGOS_ROOT"
# shellcheck source=build/common.sh
. build/common.sh

TOOL="$AGOS_ROOT/.build/alpine"
WORK="$TOOL/work"

drop_mounts "$TOOL"
ensure_toolroot "$TOOL"
rm -rf "$WORK"
mkdir -p "$WORK/rootfs" "$WORK/apk-cache"
cp build/repositories build/world "$WORK/"

set +e
tool_sh "apk add --root /work/rootfs --initdb \
	--keys-dir /etc/apk/keys \
	--repositories-file /work/repositories \
	--cache-dir /work/apk-cache \
	\$(tr '\n' ' ' < /work/world)"
set -e
while read -r pkg; do
	tool_sh "apk --root /work/rootfs info -e $pkg" >/dev/null || die "не встал пакет $pkg, packages.lock не изменён"
done < build/world

python3 build/packages.py lock --rootfs "$WORK/rootfs" --cache "$WORK/apk-cache"
rm -rf "$WORK"
echo "agos: посмотрите git diff packages.lock, затем make m1-check"
