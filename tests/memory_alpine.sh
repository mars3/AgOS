#!/bin/bash
# Память в простое и под нехваткой (ADR 0045) на той же Alpine, что и образ. Нужны Docker и root на машине
# (zram включается в её ядре). Настоящая модель не нужна: берётся крошечная, 19 МБ.
set -euo pipefail
cd "$(dirname "$0")/.."

CACHE=${AGOS_MEMORY_CACHE:-$PWD/.build/memory}
mkdir -p "$CACHE"
tiny=$CACHE/stories15M-q4_0.gguf
[ -s "$tiny" ] || curl -fsSL --retry 3 -o "$tiny" https://huggingface.co/ggml-org/models/resolve/main/tinyllamas/stories15M-q4_0.gguf
sudo modprobe zram
# На машинах GitHub zram0 иногда уже занят их собственной подкачкой, и проверке своей не включить.
# Освобождаем только там: на своей машине чужую подкачку не трогать.
if [ -n "${CI:-}" ] && grep -q '^/dev/zram0 ' /proc/swaps; then
	sudo swapoff /dev/zram0
	echo 1 | sudo tee /sys/block/zram0/reset > /dev/null
fi

docker run --rm -i --privileged -v "$PWD:/repo:ro" -v "$tiny:/tiny.gguf:ro" alpine:3.25.1 sh -eu <<'IN'
apk add --no-cache -q llama-server libggml-cpu earlyoom openrc curl python3
apk list -I 2>/dev/null | grep -E '^(llama|libggml|earlyoom|openrc)'
mkdir -p /run/openrc /run/agos
touch /run/openrc/softlevel

echo "--- udev видит исправления из /run/modprobe.d"
apk add --no-cache -q kmod
mkdir -p /run/modprobe.d
echo 'dmi:* snd-hda-intel model=agos-check' > /tmp/table
sh /repo/hw/agos-hwquirks /tmp/table
# Та же libkmod, которой модули загружает udev.
modprobe -c | grep 'options snd_hda_intel model=agos-check'
rm /run/modprobe.d/agos-quirks.conf

echo "--- режим фокуса под busybox, с настоящей заморозкой"
sh /repo/tests/focus_check.sh

echo "--- модель уходит из памяти в простое"
llama-server --model /tiny.gguf --host /run/llm.sock --parallel 1 --ctx-size 4096 --cache-ram 0 --ctx-checkpoints 4 \
	--load-mode none --reasoning off --offline --no-ui --no-slots --device none --sleep-idle-seconds 5 > /tmp/llm.log 2>&1 &
pid=$!
get() {
	path=$1
	shift
	curl -fsS --max-time 60 --unix-socket /run/llm.sock "http://localhost$path" "$@"
}
ask() { get /completion -H 'Content-Type: application/json' -d '{"prompt":"Once upon a time","n_predict":16}' | grep -q '"content"'; }
# Память самого процесса: файл модели в кэше ядро отдаст и так.
anon() { awk '/^RssAnon/ { print int($2 / 1024) }' "/proc/$pid/status"; }
n=0
until get /health > /dev/null 2>&1; do
	n=$((n + 1))
	[ $n -lt 60 ] || { cat /tmp/llm.log; exit 1; }
	sleep 1
done
ask
loaded=$(anon)
sleep 12
get /props | grep -q '"is_sleeping":true'
asleep=$(anon)
get /health
echo
get /props | grep -q '"is_sleeping":true'
echo "память движка: с моделью $loaded МиБ, в простое $asleep МиБ"
[ $((loaded - asleep)) -ge 10 ]
ask
echo "после простоя отвечает снова"
kill -TERM $pid
code=0
wait $pid || code=$?
# agos-llm считает такой выход отобранной памятью, а не сбоем видеокарты.
echo "выход по SIGTERM: $code"
[ $code = 0 ] || [ $code = 143 ]

echo "--- earlyoom закрывает модель, а не службы"
cat > /tmp/hog.py <<'PY'
import ctypes, sys, time
ctypes.CDLL(None).prctl(15, sys.argv[1].encode(), 0, 0, 0)
block = bytearray(int(sys.argv[2]) << 20)
for i in range(0, len(block), 4096):
    block[i] = 1
time.sleep(600)
PY
python3 /tmp/hog.py agos-broker 300 &
python3 /tmp/hog.py agos-shell 200 &
python3 /tmp/hog.py llama-server 30 &
model=$!
sleep 3
# Те же слова, что в службе, только пороги такие, чтобы сработал сразу, и без настоящего сигнала.
args=$(sed -n 's/^command_args="\(.*\)"$/\1/p' /repo/hw/agos-oom.openrc | sed 's/-m 5 -s 10/-m 99 -s 100/')
eval "timeout 5 earlyoom --dryrun $args" > /tmp/oom.log 2>&1 || true
head -20 /tmp/oom.log
grep -E 'SIGTERM to process' /tmp/oom.log | head -1 | grep -q "process $model .*llama-server"
kill $(jobs -p) 2>/dev/null || true

echo "--- службу прав не закрывает и ядро"
install -m 0755 /repo/control/openrc/agos-journal /etc/init.d/agos-journal
sed -i 's/need localmount/true/' /etc/init.d/agos-journal
printf '#!/bin/sh\nexec sleep 600\n' > /usr/libexec/agos-journal
chmod +x /usr/libexec/agos-journal
rc-service agos-journal start
sleep 1
guarded=$(pgrep -f 'sleep 600' | head -1)
echo "oom_score_adj: $(cat /proc/$guarded/oom_score_adj)"
[ "$(cat /proc/$guarded/oom_score_adj)" = -1000 ]

echo "--- сжатая подкачка"
install -m 0755 /repo/hw/agos-memory.openrc /etc/init.d/agos-memory
sed -i 's/need localmount/true/' /etc/init.d/agos-memory
rc-service agos-memory start
grep zram0 /proc/swaps
grep -q '\[zstd\]' /sys/block/zram0/comp_algorithm
rc-service agos-memory stop

echo "--- ступень этой машины"
sh /repo/hw/agos-hwprobe /run/agos/tier
cat /run/agos/tier
IN
echo "Память проверена"
