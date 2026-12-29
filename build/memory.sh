#!/bin/bash
# Ступени железа и защита памяти в образе (ADR 0045). Вызывается из build/image.sh.
set -euo pipefail

AGOS_ROOT=$(cd "$(dirname "$0")/.." && pwd)
cd "$AGOS_ROOT"
# shellcheck source=build/common.sh
. build/common.sh

ROOTFS="$AGOS_ROOT/.build/alpine/work/rootfs"

echo "agos: ступени железа и память"
install -D -m 0755 hw/agos-hwprobe "$ROOTFS/usr/libexec/agos-hwprobe"
for name in agos-hwprobe agos-memory agos-oom; do
	install -m 0755 "hw/$name.openrc" "$ROOTFS/etc/init.d/$name"
done
[ -x "$ROOTFS/usr/bin/earlyoom" ] || die "нет earlyoom"
install -D -m 0644 THIRD_PARTY_NOTICES.md "$ROOTFS/usr/share/licenses/agos/THIRD_PARTY_NOTICES.md"
