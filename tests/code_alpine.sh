#!/bin/bash
# Claude Code и Codex под той же Alpine, что и образ. Нужны Docker и интернет: программы скачиваются у производителей.
set -euo pipefail
cd "$(dirname "$0")/.."

CACHE=${AGOS_CODE_CACHE:-$PWD/.build/code}
mkdir -p "$CACHE"/{cargo,target}
docker run --rm -i --cap-add SYS_ADMIN --cap-add NET_ADMIN --security-opt seccomp=unconfined --security-opt apparmor=unconfined --security-opt systempaths=unconfined \
	-v "$PWD:/repo:ro" -v "$CACHE:/cache" -e CARGO_HOME=/cache/cargo -e CARGO_TARGET_DIR=/cache/target \
	alpine:3.25.1 sh -eu <<'IN'
apk add --no-cache -q bash bubblewrap cargo curl git pkgconf libxkbcommon-dev wayland-dev
cargo build --release --locked --manifest-path /repo/shell/Cargo.toml --bin agos-code
install /cache/target/release/agos-code /usr/bin/
install -D /repo/cloud/code/xdg-open /usr/libexec/agos/code/xdg-open
install -D -m 0644 /repo/cloud/code/managed-settings.json /etc/claude-code/managed-settings.json
install -D -m 0644 /repo/cloud/code/requirements.toml /etc/codex/requirements.toml
adduser -D -u 1000 agos
mkdir -p /usr/share/agos && cp -r /repo/agent/skills /usr/share/agos/skills
/repo/tests/code_inside.sh
IN
