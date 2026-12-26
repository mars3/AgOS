#!/bin/bash
# Внешние агенты под той же Alpine, что и образ. Нужны Docker и интернет: проверяется и настоящий отказ сервиса.
set -euo pipefail
cd "$(dirname "$0")/.."

CACHE=${AGOS_CLOUD_CACHE:-$PWD/.build/cloud}
mkdir -p "$CACHE"/{cargo,target,ready,go}
[ -e "$CACHE/src/.agos" ] || cloud/fetch.sh "$CACHE/src"
docker run --rm -i --cap-add SYS_ADMIN --cap-add NET_ADMIN --cap-add SYS_PTRACE --security-opt seccomp=unconfined --security-opt apparmor=unconfined --security-opt systempaths=unconfined \
	-v "$PWD:/repo:ro" -v "$CACHE:/cache" -e CARGO_HOME=/cache/cargo -e CARGO_TARGET_DIR=/cache/target -e GOPATH=/cache/go -e GOCACHE=/cache/go/build \
	alpine:3.25.1 sh -eu <<'IN'
apk add --no-cache -q bubblewrap cargo go linux-headers python3 curl util-linux-misc procps-ng
[ -x /cache/ready/magpie ] || /repo/cloud/build /cache/src /cache/ready
ls -l /cache/ready/magpie
for part in control cloud agent; do cargo build --release --locked --manifest-path /repo/$part/Cargo.toml; done
install -D /cache/ready/magpie /usr/libexec/agos/magpie
for s in journal tools broker cloud agent; do install -D /cache/target/release/agos-$s /usr/libexec/agos-$s; done
install /cache/target/release/agos-log /cache/target/release/agos /usr/bin/
adduser -D -u 1000 agos
for name in agos-journal agos-broker agos-trust agos-tools agos-agent agos-cloud; do
	addgroup -S $name
	adduser -S -D -H -h /var/empty -s /sbin/nologin -G $name $name
done
mkdir -p /usr/share/agos && cp -r /repo/agent/skills /usr/share/agos/skills
/repo/tests/cloud_inside.sh
IN
