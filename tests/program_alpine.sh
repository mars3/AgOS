#!/bin/bash
# Терминал и программы Linux (ADR 0036) на той же Alpine, что и в образе: слой поверх копии системы,
# установка, перезагрузка, безопасный режим, возврат к заводской системе. Нужны Docker и интернет.
# Снимки остаются в .build/program/shots.
set -euo pipefail
cd "$(dirname "$0")/.."
mkdir -p .build/program/shots
sudo -n modprobe -a btrfs squashfs overlay loop 2>/dev/null || true
docker run --rm --privileged -v "$PWD:/repo:ro" -v "$PWD/.build/program:/out" alpine:3.25.1 sh /repo/tests/program_inside.sh
