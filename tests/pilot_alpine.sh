#!/bin/bash
# Стол агента на той же Alpine, что и в образе: настоящие labwc, Firefox и редактор (ADR 0054).
# Образ не собирается. Нужен Docker. Снимок остаётся в .build/pilot/shots.
set -euo pipefail
cd "$(dirname "$0")/.."
out=$PWD/.build/pilot
mkdir -p "$out/shots"
docker run --rm -i --privileged -v "$PWD:/repo:ro" -v "$out:/out" alpine:3.25.1 sh -eu < tests/pilot_inside.sh
