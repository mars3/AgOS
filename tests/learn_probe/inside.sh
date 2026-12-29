#!/bin/bash
# Проба (ADR 0065): agent/agos-train целиком внутри Alpine, PyTorch в ubuntu-base под bwrap, настоящая Qwen.
# `agos` и `agos-ubuntu` здесь подставные: первый отдаёт готовые пары, второй только запускает команду в ubuntu.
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
cat > "$work/inside/agos-ubuntu" <<'SH'
#!/bin/sh
[ "$1" = run ] || exit 2
shift
exec bwrap --unshare-pid --bind /var/agos/ubuntu / --proc /proc --dev /dev --tmpfs /tmp --bind "$HOME" "$HOME" \
	--ro-bind /etc/resolv.conf /etc/resolv.conf --setenv PATH /usr/bin:/bin "$@"
SH
chmod +x "$work/inside/agos" "$work/inside/agos-ubuntu"

docker run --rm --privileged -v "$PWD:/repo:ro" -v "$work:/work" alpine:3.25.1 sh -eu -c '
	apk add --no-cache -q bubblewrap ca-certificates-bundle
	base=https://cdimage.ubuntu.com/ubuntu-base/releases/24.04/release
	wget -q "$base/SHA256SUMS"
	name=$(awk "/base-amd64.tar.gz/ {print substr(\$2, 2)}" SHA256SUMS | tail -1)
	wget -q "$base/$name"
	grep " \*$name\$" SHA256SUMS | sed "s/ \*/  /" | sha256sum -c
	mkdir -p /var/agos/ubuntu /root/home
	tar -xzf "$name" -C /var/agos/ubuntu
	export HOME=/root/home PATH=/work/inside:$PATH
	start=$(date +%s)
	sh /repo/agent/agos-train
	echo "секунд всего: $(($(date +%s) - start))"
	du -sh "$HOME/Обучение" /var/agos/ubuntu'
