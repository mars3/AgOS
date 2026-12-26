#!/bin/bash
# Браузер на той же Alpine, что и в образе, внутри labwc без экрана. Нужен Docker.
# Снимки остаются в .build/browser/shots.
set -euo pipefail
cd "$(dirname "$0")/.."
OUT=$PWD/.build/browser
mkdir -p "$OUT/shots"
browser/fetch.sh "$OUT"
docker run --rm -i --privileged -e VARIANT -v "$PWD:/repo:ro" -v "$OUT:/out" alpine:3.25.1 sh -eu < tests/browser_inside.sh
