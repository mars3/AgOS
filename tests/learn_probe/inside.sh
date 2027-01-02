#!/bin/bash
# Проба (ADR 0065): agent/agos-train целиком внутри Alpine, PyTorch в среде agos-ubuntu, настоящая Qwen.
# `agos` здесь подставной: он только отдаёт готовые пары и смотрит на слой.
set -euo pipefail
cd "$(dirname "$0")/../.."
work=$PWD/.build/probe
[ -f "$work/pairs.jsonl" ] || { echo "сначала run.sh: он складывает pairs.jsonl" >&2; exit 1; }
mkdir -p "$work/inside"
# Двенадцать пар и шесть обычных просьб: проверяется дорога, а не качество.
python3 - "$work" <<'PY'
import json, sys
rows = [json.loads(l) for l in open(sys.argv[1] + "/pairs.jsonl")]
teach = [r for r in rows[1:] if "answer" in r][:12]
usual = [r for r in rows[1:] if "answer" not in r][:6]
with open(sys.argv[1] + "/inside/pairs.jsonl", "w") as f:
    for r in [{"pack": 1, "pairs": len(teach)}] + teach + usual:
        print(json.dumps(r, ensure_ascii=False), file=f)
PY
cat > "$work/inside/agos" <<'SH'
#!/bin/sh
case "$2" in
собери) cp /repo/agent/learn.py /work/inside/pairs.jsonl "$HOME/Обучение/" ;;
принеси) head -c 4 "$3" | grep -q GGUF && ls -l "$3" ;;
esac
SH
# Настоящая среда Ubuntu из ветки программ (ADR 0067), пока она не слита сюда.
if [ -f programs/agos-ubuntu ]; then
	cp programs/agos-ubuntu "$work/inside/agos-ubuntu"
else
	curl -fsS -o "$work/inside/agos-ubuntu" https://raw.githubusercontent.com/mars3/AgOS/f1380f2/programs/agos-ubuntu
fi
chmod +x "$work/inside/agos" "$work/inside/agos-ubuntu"

docker run --rm --privileged -v "$PWD:/repo:ro" -v "$work:/work" alpine:3.25.1 sh -eu -c '
	apk add --no-cache -q bubblewrap ca-certificates-bundle curl flock
	mkdir -p /home/agos
	export HOME=/home/agos PATH=/work/inside:$PATH
	agos-ubuntu setup
	start=$(date +%s)
	sh /repo/agent/agos-train
	echo "секунд всего: $(($(date +%s) - start))"
	du -sh "$HOME/Обучение" /var/agos/ubuntu'
