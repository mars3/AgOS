#!/bin/bash
# Офис под Alpine без монитора: вид, помощник, границы доступа. Нужны Docker и root (сборка офиса в корне Alpine).
# Снимки остаются в .build/office/shots.
set -euo pipefail
cd "$(dirname "$0")/.."
OUT=$PWD/.build/office
rm -rf "$OUT"
mkdir -p "$OUT/shots"
build/office.sh --ready
apps/genoffice/electron.sh .packages/edge "$OUT"
docker run --rm --privileged -v "$PWD:/repo:ro" -v "$OUT:/out" alpine:3.25.1 sh -eu /repo/tests/office_inside.sh
