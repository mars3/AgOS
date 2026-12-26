#!/bin/bash
# Просьбы к своей модели в офисе: tests/office_ai.sh [доля/долей]. Та же Alpine и те же ключи, что у agos-llm. Нужен Docker.
set -euo pipefail
cd "$(dirname "$0")/.."
CACHE=${AGOS_AI_CACHE:-$PWD/.build/ai}
weights=$(build/model.sh "$CACHE")
chmod a+r "$weights"
docker run --rm -v "$PWD:/repo:ro" -v "$weights:/model.gguf:ro" alpine:3.25.1 sh -euc '
apk add --no-cache -q llama-server libggml-cpu nodejs
llama-server --model /model.gguf --port 8080 --parallel 1 --ctx-size 4096 --cache-ram 0 --ctx-checkpoints 4 \
	--load-mode none --device none --reasoning off --offline --no-ui --no-slots > /tmp/llm.log 2>&1 &
until wget -q -O /dev/null http://127.0.0.1:8080/health 2>/dev/null; do sleep 1; kill -0 $! || { cat /tmp/llm.log; exit 1; }; done
node --no-warnings /repo/tests/office_ai.mjs http://127.0.0.1:8080 "$1"' sh "${1:-0/1}"
