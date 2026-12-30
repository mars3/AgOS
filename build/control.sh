#!/bin/bash
# Журнал, служба прав, инструменты, экран доверия (ADR 0021) и поиск (ADR 0025).
# Вызывается из build/image.sh после build/voice.sh и до build/ai.sh.
set -euo pipefail

AGOS_ROOT=$(cd "$(dirname "$0")/.." && pwd)
cd "$AGOS_ROOT"
# shellcheck source=build/common.sh
. build/common.sh

TOOL="$AGOS_ROOT/.build/alpine"
ROOTFS="$TOOL/work/rootfs"

echo "agos: служба прав"
tool_sh "apk add --no-cache cargo pkgconf libxkbcommon-dev wayland-dev"
for part in broker control trust search; do
	mkdir -p "$TOOL/$part"
	rm -rf "${TOOL:?}/${part:?}/src"
	cp -r "$part/Cargo.toml" "$part/Cargo.lock" "$part/src" "$TOOL/$part/"
done
install -D -m 0644 THIRD_PARTY_NOTICES "$ROOTFS/usr/share/licenses/agos/THIRD_PARTY_NOTICES"
install -D -m 0644 voice/src/peer.rs "$TOOL/voice/src/peer.rs"
for part in apps.rs look.rs interface.md; do
	install -D -m 0644 "shell/src/$part" "$TOOL/shell/src/$part"
done
mkdir -p "$TOOL/shell/fonts"
cp shell/fonts/*.ttf "$TOOL/shell/fonts/"
for part in control trust search; do
	tool_sh "cd /$part && CARGO_HOME=/shell/cargo cargo build --release --locked"
done

for name in agos-journal agos-broker agos-tools agos-keys agos-root; do
	install -D -m 0755 "$TOOL/control/target/release/$name" "$ROOTFS/usr/libexec/$name"
done
# Сбои программ человека (ADR 0030). Снимок памяти ядро отдаёт программе, на диск он не попадает.
install -m 0755 "$TOOL/control/target/release/agos-crash" "$ROOTFS/usr/libexec/agos-crash"
install -D -m 0644 build/files/agos-crash.conf "$ROOTFS/etc/sysctl.d/agos-crash.conf"
install -m 0755 "$TOOL/search/target/release/agos-search" "$ROOTFS/usr/libexec/agos-search"
install -m 0755 "$TOOL/control/target/release/agos-log" "$ROOTFS/usr/bin/agos-log"
install -m 0755 "$TOOL/trust/target/release/agos-trust" "$ROOTFS/usr/libexec/agos-trust"
# Диски компьютера ИИ подключает по просьбе человека (ADR 0038), сами они остаются закрыты для записи.
install -D -m 0755 build/files/agos-disks "$ROOTFS/usr/sbin/agos-disks"
# Починка Wi‑Fi и браузера после «да» (ADR 0042).
install -D -m 0755 build/files/agos-fix "$ROOTFS/usr/sbin/agos-fix"
install -m 0755 control/openrc/agos-* search/openrc/agos-search "$ROOTFS/etc/init.d/"

for name in agos-journal agos-broker agos-trust agos-keys agos-search; do
	chroot "$ROOTFS" /usr/sbin/addgroup -S "$name"
	chroot "$ROOTFS" /usr/sbin/adduser -S -D -H -h /var/empty -s /sbin/nologin -G "$name" "$name"
done
# Группа audio открывает регулятор громкости. Других групп у службы нет.
chroot "$ROOTFS" /usr/sbin/adduser -S -D -H -h /var/empty -s /sbin/nologin -G audio agos-tools
