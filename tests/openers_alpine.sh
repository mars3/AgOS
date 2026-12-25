#!/bin/bash
# Видео, музыка, тексты и Office на той же Alpine, что и в образе, внутри labwc без экрана. Нужен Docker.
# Снимки остаются в .build/openers/shots.
set -euo pipefail
cd "$(dirname "$0")/.."
OUT=$PWD/.build/openers
mkdir -p "$OUT/shots"
browser/fetch.sh "$OUT"
docker run --rm --privileged -v "$PWD:/repo:ro" -v "$OUT:/out" alpine:3.25.1 sh -eu /repo/tests/openers_inside.sh
