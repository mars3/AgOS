#!/bin/bash
# Внешние ИИ в образе (ADR 0027): служба agos-cloud, magpie закреплённого коммита и программа «Агенты».
# Вызывается из build/image.sh после build/control.sh и до build/ai.sh: agos-agent берёт отсюда разговор со службой.
set -euo pipefail

AGOS_ROOT=$(cd "$(dirname "$0")/.." && pwd)
cd "$AGOS_ROOT"
# shellcheck source=build/common.sh
. build/common.sh

TOOL="$AGOS_ROOT/.build/alpine"
ROOTFS="$TOOL/work/rootfs"
# magpie собирается минуты, поэтому готовый лежит рядом с пакетами под номером своих исходников.
READY=".packages/magpie-$(cloud/fetch.sh --id)"

if [ ! -d "$READY" ]; then
	echo "agos: сборка magpie"
	mkdir -p "$TOOL/magpie"
	rm -rf "$TOOL/magpie/ready"
	mkdir "$TOOL/magpie/ready"
	cloud/fetch.sh "$TOOL/magpie/src"
	cp cloud/build "$TOOL/magpie/build"
	tool_sh "GOPATH=/magpie/go GOCACHE=/magpie/cache /magpie/build /magpie/src /magpie/ready"
	mkdir -p .packages
	rm -rf .packages/magpie-*
	mv "$TOOL/magpie/ready" "$READY"
fi

echo "agos: внешние ИИ"
mkdir -p "$TOOL/cloud"
rm -rf "$TOOL/cloud/src"
cp -r cloud/Cargo.toml cloud/Cargo.lock cloud/src "$TOOL/cloud/"
# Криптография для https (aws-lc) собирается из C и берёт linux/random.h.
tool_sh "apk add --no-cache linux-headers"
tool_sh "cd /cloud && CARGO_HOME=/shell/cargo cargo build --release --locked"
install -D -m 0755 "$READY/magpie" "$ROOTFS/usr/libexec/agos/magpie"
install -D -m 0644 -t "$ROOTFS/usr/share/licenses/magpie" "$READY/LICENSE.txt" "$READY/THIRD_PARTY_NOTICES.txt"
install -m 0755 "$TOOL/cloud/target/release/agos-cloud" "$ROOTFS/usr/libexec/agos-cloud"
install -m 0755 cloud/openrc/agos-cloud "$ROOTFS/etc/init.d/agos-cloud"
install -m 0755 "$TOOL/shell/target/release/agos-agents" "$ROOTFS/usr/bin/agos-agents"
install -D -m 0644 -t "$ROOTFS/usr/share/applications" cloud/desktop/agos-agents.desktop cloud/desktop/agos-code.desktop cloud/desktop/agos-school.desktop
install -m 0755 "$TOOL/shell/target/release/agos-school" "$ROOTFS/usr/bin/agos-school"
# Claude Code и Codex в образ не входят (ADR 0031): их ставит человек, а это только окно и песочница.
install -m 0755 "$TOOL/shell/target/release/agos-code" "$ROOTFS/usr/bin/agos-code"
install -D -m 0755 cloud/code/xdg-open "$ROOTFS/usr/libexec/agos/code/xdg-open"
install -D -m 0755 cloud/code/sudo "$ROOTFS/usr/libexec/agos/full/sudo"
install -D -m 0644 cloud/code/managed-settings.json "$ROOTFS/etc/claude-code/managed-settings.json"
install -D -m 0644 cloud/code/requirements.toml "$ROOTFS/etc/codex/requirements.toml"
install -D -m 0644 cloud/code/foot.ini "$ROOTFS/usr/share/agos/foot.ini"

chroot "$ROOTFS" /usr/sbin/addgroup -S agos-cloud
chroot "$ROOTFS" /usr/sbin/adduser -S -D -H -h /var/empty -s /sbin/nologin -G agos-cloud agos-cloud
