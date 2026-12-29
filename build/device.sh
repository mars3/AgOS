#!/bin/bash
# Свои устройства и платформа (ADR 0048): брандмауэр, диспетчер операций,
# ключ SSH в TPM, модель по WireGuard. Вызывается из build/image.sh после
# build/ai.sh: нужна группа agos-agent и пользователь agos.
set -euo pipefail

AGOS_ROOT=$(cd "$(dirname "$0")/.." && pwd)
cd "$AGOS_ROOT"
# shellcheck source=build/common.sh
. build/common.sh

TOOL="$AGOS_ROOT/.build/alpine"
ROOTFS="$TOOL/work/rootfs"
FILES=build/files/device

echo "agos: свои устройства"
tool_sh "apk add --no-cache cargo go"
mkdir -p "$TOOL/peer" "$TOOL/tpm"
rm -rf "$TOOL/peer/src"
cp -r peer/Cargo.toml peer/Cargo.lock peer/src "$TOOL/peer/"
cp peer/tpm/go.mod peer/tpm/go.sum "$TOOL/tpm/"
tool_sh "cd /peer && CARGO_HOME=/shell/cargo cargo build --release --locked"
# ssh-tpm-agent в Alpine нет. Версия и суммы всех модулей закреплены в peer/tpm.
tool_sh "cd /tpm && CGO_ENABLED=0 GOTOOLCHAIN=local GOPATH=/shell/go GOFLAGS=-mod=readonly go build -trimpath -ldflags='-s -w' -o out/ \
	github.com/foxboron/ssh-tpm-agent/cmd/ssh-tpm-agent \
	github.com/foxboron/ssh-tpm-agent/cmd/ssh-tpm-keygen \
	github.com/foxboron/ssh-tpm-agent/cmd/ssh-tpm-add"

install -m 0755 "$TOOL/peer/target/release/agos-link" "$ROOTFS/usr/libexec/agos-link"
install -m 0755 -t "$ROOTFS/usr/bin" "$TOOL/tpm/out/"ssh-tpm-{agent,keygen,add}
install -D -m 0644 peer/tpm/LICENSE.ssh-tpm-agent "$ROOTFS/usr/share/licenses/ssh-tpm-agent/LICENSE"

install -m 0755 "$FILES/agos-platform" "$FILES/agos-device" "$ROOTFS/usr/sbin/"
install -D -m 0755 -t "$ROOTFS/usr/libexec/agos/platform/pc" "$FILES/platform/pc/"*
install -m 0755 "$FILES/agos-key" "$ROOTFS/usr/bin/agos-key"
install -D -m 0644 "$FILES/agos-ssh.sh" "$ROOTFS/etc/profile.d/agos-ssh.sh"
install -D -m 0644 "$FILES/60-agos-tpm.rules" "$ROOTFS/etc/udev/rules.d/60-agos-tpm.rules"
install -D -m 0644 "$FILES/firewall.nft" "$ROOTFS/etc/agos/firewall.nft"
install -m 0755 "$FILES/agos-firewall" "$FILES/agos-share" "$FILES/agos-borrow" "$ROOTFS/etc/init.d/"
install -m 0755 "$FILES/agos-link-service" "$ROOTFS/etc/init.d/agos-link"

grep -q '^tss:' "$ROOTFS/etc/group" || chroot "$ROOTFS" /usr/sbin/addgroup -S tss
chroot "$ROOTFS" /usr/sbin/addgroup agos tss
# Пользователь без группы: разговор с моделью ему открывает служба (agos-agent).
chroot "$ROOTFS" /usr/sbin/addgroup -S agos-link
chroot "$ROOTFS" /usr/sbin/adduser -S -D -H -h /var/empty -s /sbin/nologin -G agos-link agos-link
