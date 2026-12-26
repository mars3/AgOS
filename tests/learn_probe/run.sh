#!/bin/bash
# Проба обучения: полные веса Qwen3.5-2B учит PEFT, выученное прикладывает llama-server из Alpine к сжатому файлу AgOS.
set -euo pipefail
cd "$(dirname "$0")/../.."
LLAMA=c6fb3b5be2209f6c12339833198190f6f6829581
work=$PWD/.build/probe
mkdir -p "$work"
lscpu | grep -E 'Model name|^CPU\(s\)|Thread'; free -g | head -2
lscpu | grep -oE 'avx2|avx512f|avx512_bf16|amx_bf16' | sort -u | tr '\n' ' '; echo

python3 -m venv "$work/v"
"$work/v/bin/pip" install -q --index-url https://download.pytorch.org/whl/cpu torch==2.16.0
"$work/v/bin/pip" install -q transformers==5.27.1 peft==0.22.0 sentencepiece
"$work/v/bin/python" - "$work" <<'P'
import sys
from huggingface_hub import HfApi, snapshot_download
rev = HfApi().model_info("Qwen/Qwen3.5-2B").sha
print("Qwen/Qwen3.5-2B", rev)
snapshot_download("Qwen/Qwen3.5-2B", revision=rev, local_dir=sys.argv[1] + "/base")
P
du -shL "$work/base"

(cd tests/learn_probe && PYTHONUNBUFFERED=1 "$work/v/bin/python" train.py "$work/base" "$work/lora" 3 float32)

git clone -q --filter=blob:none --no-checkout https://github.com/ggml-org/llama.cpp "$work/llama"
git -C "$work/llama" checkout -q "$LLAMA"
"$work/v/bin/python" "$work/llama/convert_lora_to_gguf.py" --base "$work/base" --outtype f16 --outfile "$work/lora.gguf" "$work/lora" 2>&1 | tail -4
ls -la "$work/lora" "$work/lora.gguf"

weights=$(build/model.sh "$work")
docker run --rm -i -v "$PWD:/repo:ro" -v "$work:/work:ro" -v "$weights:/m.gguf:ro" alpine:3.25.1 sh -eu <<'IN'
apk add --no-cache -q llama-server libggml-cpu python3
apk list -I 2>/dev/null | grep llama-server
llama-server --model /m.gguf --lora /work/lora.gguf --lora-init-without-apply --host 127.0.0.1 --port 8099 --parallel 1 --ctx-size 4096 --device none --reasoning off --offline > /tmp/log 2>&1 &
n=0; until wget -q -O- http://127.0.0.1:8099/health > /dev/null 2>&1; do n=$((n+1)); [ $n -lt 120 ] || { tail -40 /tmp/log; exit 1; }; sleep 1; done
grep -i lora /tmp/log | head -5 || true
cd /repo/tests/learn_probe && PYTHONDONTWRITEBYTECODE=1 python3 serve.py
IN
