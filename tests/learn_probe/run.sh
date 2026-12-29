#!/bin/bash
# Проба обучения (ADR 0043): полные веса Qwen3.5-2B учит agent/learn.py на выдуманных парах,
# слой прикладывает llama-server из Alpine к сжатому файлу AgOS. Запросы те же, что у службы.
#
#   tests/learn_probe/run.sh ["ключи learn.py" ...]    каждый набор ключей это отдельный слой
set -euo pipefail
cd "$(dirname "$0")/../.."
work=$PWD/.build/probe
mkdir -p "$work"
[ $# -gt 0 ] || set -- ""
lscpu | grep 'Model name'; free -g | head -2

sudo install -D -m 0644 browser/agos-browser.desktop /usr/share/applications/agos-browser.desktop
python3 tests/learn_probe/data.py | cargo run -q --manifest-path agent/Cargo.toml --example learn_probe > "$work/bodies.jsonl"
weights=$(build/model.sh "$work" 2> /dev/null)
alpine() {
	docker run --rm -i -v "$PWD:/repo:ro" -v "$work:/work" -v "$weights:/m.gguf:ro" alpine:3.25.1 sh -eu -c '
		apk add --no-cache -q llama-server libggml-cpu python3
		what=$1; shift
		llama-server --model /m.gguf "$@" --host 127.0.0.1 --port 8099 --parallel 1 --ctx-size 4096 --device none --reasoning off --offline > /tmp/log 2>&1 &
		n=0; until wget -q -O- http://127.0.0.1:8099/health > /dev/null 2>&1; do n=$((n+1)); [ $n -lt 120 ] || { tail -40 /tmp/log; exit 1; }; sleep 1; done
		PYTHONDONTWRITEBYTECODE=1 python3 /repo/tests/learn_probe/serve.py $what' sh "$@"
}
alpine fold
[ -z "${PACK_ONLY:-}" ] || exit 0
command -v uv > /dev/null || pip install -q --break-system-packages uv
n=0
for keys; do
	n=$((n + 1))
	echo "=== learn.py $keys"
	# shellcheck disable=SC2086
	uv run -q agent/learn.py --pairs "$work/pairs.jsonl" --out "$work/$n.gguf" $keys 2>&1 | tr '\r' '\n' | grep -vE '^Готово [0-9]*[1-9]%|it/s|^$'
	ls -l "$work/$n.gguf" | awk '{print "байт:", $5}'
	alpine judge --lora "/work/$n.gguf" --lora-init-without-apply
done
