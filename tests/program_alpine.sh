#!/bin/bash
# Терминал и программы Linux (ADR 0037) на той же Alpine, что и в образе: слой поверх копии системы,
# пакеты Ubuntu (ADR 0067),
# установка, перезагрузка, безопасный режим, возврат к заводской системе. Нужны Docker и интернет.
# Снимки остаются в .build/program/shots.
set -euo pipefail
cd "$(dirname "$0")/.."
mkdir -p .build/program/shots
sudo -n modprobe -a btrfs squashfs overlay loop 2>/dev/null || true
# Ubuntu 24.04 на GitHub не даёт человеку свои пространства имён, в AgOS ядро даёт.
sudo -n sysctl -qw kernel.apparmor_restrict_unprivileged_userns=0 2>/dev/null || true
docker run --rm --privileged -v "$PWD:/repo:ro" -v "$PWD/.build/program:/out" alpine:3.25.1 sh /repo/tests/program_inside.sh
