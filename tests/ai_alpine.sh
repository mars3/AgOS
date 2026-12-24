#!/bin/bash
# ИИ-служба собирается на той же Alpine, что и образ, и говорит с настоящей моделью. Нужен Docker.
set -euo pipefail
cd "$(dirname "$0")/.."

CACHE=${AGOS_AI_CACHE:-$PWD/.build/ai}
mkdir -p "$CACHE/cargo" "$CACHE/target"
weights=$(build/model.sh "$CACHE")
chmod a+r "$weights"

# SYS_ADMIN нужен, чтобы уйти из сети, SYS_NICE и SYS_PTRACE только проверке.
docker run --rm -i --cap-add SYS_ADMIN --cap-add SYS_PTRACE --security-opt seccomp=unconfined --security-opt apparmor=unconfined \
	-v "$PWD:/repo:ro" -v "$CACHE:/cache" -v "$weights:/var/agos/models/llm/$(basename "$weights"):ro" \
	-e CARGO_HOME=/cache/cargo -e CARGO_TARGET_DIR=/cache/target \
	alpine:3.25.1 sh -eu <<'IN'
apk add --no-cache -q cargo llama-server libggml-cpu
apk list -I 2>/dev/null | grep -E '^(llama|libggml)'
cp -r /repo/agent /repo/voice /tmp/ && cd /tmp/agent
cargo build --release --locked
cargo test --locked
install -m 0755 /cache/target/release/agos-llm /cache/target/release/agos-agent /usr/libexec/
install -m 0755 /cache/target/release/agos-ask /usr/bin/
cp model.json /var/agos/models/llm/

adduser -D -u 1000 agos
for u in agos-llm agos-agent; do addgroup -S $u; adduser -S -D -H -h /var/empty -s /sbin/nologin -G $u $u; done
mkdir -p /run/agos
as_human() { su agos -s /bin/sh -c "$1"; }

/usr/libexec/agos-agent &
sleep 1
echo "до запуска модели: $(as_human agos-ask || true)"
[ "$(as_human agos-ask || true)" = loading ]

/usr/libexec/agos-llm --check
/usr/libexec/agos-llm > /tmp/llm.log 2>&1 &
began=$(date +%s)
until [ "$(as_human agos-ask || true)" = ready ]; do
	if [ $(($(date +%s) - began)) -gt 120 ]; then cat /tmp/llm.log; exit 1; fi
	sleep 1
done
echo "модель готова через $(($(date +%s) - began)) с"

pid=$(pidof llama-server)
echo "--- процесс модели"
grep -E '^(Uid|Gid|Groups|CapEff|NoNewPrivs|VmHWM|RssAnon)' "/proc/$pid/status"
[ "$(awk '/^Uid/ {print $2}' "/proc/$pid/status")" = "$(id -u agos-llm)" ]
[ "$(awk '/^CapEff/ {print $2}' "/proc/$pid/status")" = 0000000000000000 ]
# В сети остаётся только выключенная петля, снаружи порта нет.
[ "$(readlink "/proc/$pid/ns/net")" != "$(readlink /proc/self/ns/net)" ]
[ "$(tail -n +3 "/proc/$pid/net/dev" | wc -l)" = 1 ]
# Человек и другие программы к модели напрямую не попадают, только через agos-agent.
if as_human 'ls /run/agos-llm'; then echo "каталог модели открыт"; exit 1; fi
ls -la /run/agos-llm /run/agos

ask() {
	echo "--- $1"
	t=$(date +%s%N)
	as_human "agos-ask '$1'"
	echo "    ($((($(date +%s%N) - t) / 1000000)) мс)"
}
answer=$(ask 'Сколько будет 2+2? Ответь одним числом.')
echo "$answer"
echo "$answer" | grep -q 4
for q in 'Привет! Кто ты?' 'Почему небо синее?' 'Поставь будильник на 7 утра.' 'Какая сейчас погода в Алматы?' \
	'Переведи на английский: завтра я поеду к врачу.' 'Напиши короткое сообщение маме, что я задержусь на час.' \
	'Сократи: из-за ремонта дороги автобус номер 12 с понедельника пойдёт по другой улице, остановка у школы закрывается на две недели.' \
	'Мой бюджет на ремонт 800000 тенге, потратил 350000. Сколько осталось?' 'What is the capital of Kazakhstan?'; do
	ask "$q"
done
echo "--- скорость"
grep -E 'tokens per second|load time|model size|CPU.*buffer|KV|RS buffer' /tmp/llm.log || true
grep VmHWM "/proc/$pid/status"
# Вопросов в журнале движка быть не должно.
if grep -q -e 'ремонт' -e 'маме' /tmp/llm.log; then echo "вопрос попал в журнал"; exit 1; fi
IN
