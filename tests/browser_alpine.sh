#!/bin/bash
# Браузер на той же Alpine, что и в образе, внутри labwc без экрана. Нужен Docker.
# Снимки остаются в .build/browser/shots.
set -euo pipefail
cd "$(dirname "$0")/.."
OUT=$PWD/.build/browser
mkdir -p "$OUT/shots"
[ -f "$OUT/ru.xpi" ] || curl -fL --retry 3 -o "$OUT/ru.xpi" https://archive.mozilla.org/pub/firefox/releases/153.9.0esr/linux-x86_64/xpi/ru.xpi
sha256sum "$OUT/ru.xpi"
curl -fsL https://archive.mozilla.org/pub/firefox/releases/153.9.0esr/SHA256SUMS | grep 'linux-x86_64/xpi/ru.xpi'
docker run --rm -i --privileged -v "$PWD:/repo:ro" -v "$OUT:/out" alpine:3.25.1 sh -eu < tests/browser_inside.sh
