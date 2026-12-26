#!/bin/sh
# Самообучение от разговора до возврата (ADR 0036) с подставными моделью и программой обучения.
# Работает от root внутри контейнера, где уже есть пользователи AgOS и собраны agos-llm и agos-learn.
set -eu
repo=$(cd "$(dirname "$0")/.." && pwd)
for p in /usr/bin/llama-server /usr/libexec/agos-finetune; do install -m 0755 "$repo/tests/learn_fake.py" $p; done
cp "$repo/agent/exam.json" /tmp/exam.json
AI=/var/agos/ai LORA=/var/agos/models/lora
mkdir -p /run/agos /var/agos/models/llm /usr/share/applications
install -d -o agos-agent -g agos-agent $AI
rm -rf $AI/learn $LORA $AI/talks*
cp "$repo/browser/agos-browser.desktop" /usr/share/applications/
cp "$repo/agent/model.json" /var/agos/models/llm/
truncate -s "$(python3 -c "import json; print(json.load(open('$repo/agent/model.json'))['size_bytes'])")" /var/agos/models/llm/Qwen3.5-2B-UD-Q4_K_XL.gguf

ask() { su agos -s /bin/sh -c "python3 -I -c '
import json, socket, sys
s = socket.socket(socket.AF_UNIX); s.connect(\"/run/agos/learn.sock\")
s.sendall(sys.argv[1].encode() + b\"\\n\")
v = json.loads(s.makefile().readline())
print(*[k + \"=\" + str(x) for k, x in v.items()], sep=\"|\")
' '$1'"; }
fail() { echo "ОШИБКА: $1: $(ask '"state"')"; tail -n 20 /tmp/learn.log /tmp/llm.log; exit 1; }
wait_for() {
	n=0
	until ask '"state"' | grep -q -- "$1"; do n=$((n + 1)); [ $n -lt "${2:-60}" ] || fail "не дождались $1"; sleep 1; done
	echo "есть: $1"
}
# Человек давно ничего не спрашивал.
talks() { python3 -I - "$@" <<'P'
import json, os, sys, time
first, last = int(sys.argv[1]), int(sys.argv[2])
with open("/var/agos/ai/talks.jsonl", "a") as f:
    for i in range(first, last):
        f.write(json.dumps({"id": i, "messages": [{"role": "user", "content": f"вопрос {i}"}, {"role": "assistant", "content": f"ответ {i}"}], "tools": ["open_app"] if i % 2 else [], "short": True}) + "\n")
        f.write(json.dumps({"id": i, "mark": "good"}) + "\n")
P
quiet_now; }
quiet_now() { chown agos-agent:agos-agent $AI/talks.jsonl; chmod 600 $AI/talks.jsonl; touch -d "$(date -d @$(($(date +%s) - 7200)) '+%Y-%m-%d %H:%M:%S')" $AI/talks.jsonl; }
server() { tr '\0' ' ' < "/proc/$(pgrep -u agos-llm -f llama-server | head -n 1)/cmdline"; }
serves() { n=0; until server 2>/dev/null | grep -q -- "$1"; do n=$((n + 1)); [ $n -lt 20 ] || fail "модель запущена не так: $(server)"; sleep 1; done; }

echo good > /tmp/learn-mode
talks 1000 1010
/usr/libexec/agos-llm > /tmp/llm.log 2>&1 & llm=$!
/usr/libexec/agos-learn > /tmp/learn.log 2>&1 & learn=$!
trap 'kill $llm $learn 2>/dev/null || true' EXIT
sleep 2

echo "--- служба не root, без сети, чужих не слушает, разговоры закрыты"
[ "$(awk '/^Uid/ {print $2}' /proc/$learn/status)" = "$(id -u agos-agent)" ]
[ "$(awk '/^CapEff/ {print $2}' /proc/$learn/status)" = 0000000000000000 ]
[ "$(tail -n +3 /proc/$learn/net/dev | wc -l)" = 1 ]
if su agos-llm -s /bin/sh -c 'python3 -I -c "import socket; socket.socket(socket.AF_UNIX).connect(\"/run/agos/learn.sock\")"' 2>/dev/null; then fail "сокет открыт не только человеку"; fi
if su agos -s /bin/sh -c "ls $LORA" 2>/dev/null; then fail "выученное открыто другим"; fi

echo "--- без разрешения и на малом числе примеров не учится"
ask '"now"' | grep -q 'trouble=Сначала включите' || fail "учится без разрешения"
ask '{"on":true}' | grep -q 'on=True' || fail "не включилось"
ask '"now"' | grep -q 'trouble=Пока примеров 10' || fail "взялся за десять примеров"

echo "--- выучила и включилась"
talks 1010 1060
ask '"now"' > /dev/null
wait_for 'phase=train' 40
wait_for 'last=Модель выучила ваши примеры' 60
serves "--lora $LORA/"
[ "$(stat -c '%U:%G %a' $LORA/*.gguf)" = "agos-agent:agos-llm 640" ] || fail "права надстройки"
[ ! -e $AI/learn/work ] || fail "разговоры остались в рабочей папке"

echo "--- стало хуже или не лучше: остаётся прежняя"
kept=$(ls $LORA/*.gguf)
for m in forgetful:разучилась same:'не стала лучше' crash:остановилась; do
	echo "${m%%:*}" > /tmp/learn-mode
	ask '"now"' > /dev/null
	wait_for "last=[^|]*${m#*:}" 90
	[ "$(ls $LORA/*.gguf)" = "$kept" ] || fail "прежняя надстройка пропала"
done

echo "--- питание пропало посреди обучения: продолжает то же дело"
echo slow > /tmp/learn-mode
ask '"now"' > /dev/null
wait_for 'phase=train' 40
sleep 2; job=$(python3 -c "import json; print(json.load(open('$AI/learn/state.json'))['job']['at'])")
kill -9 $learn; sleep 1
alive=; for c in /proc/[0-9]*/cmdline; do case "$(tr '\0' ' ' < "$c" 2>/dev/null)" in *python3*agos-finetune\ --model*) alive="$alive $c" ;; esac; done
[ -z "$alive" ] || fail "обучение пережило службу"
/usr/libexec/agos-learn >> /tmp/learn.log 2>&1 & learn=$!
sleep 1; ask '"now"' > /dev/null
wait_for 'phase=train' 40
[ "$(python3 -c "import json; print(json.load(open('$AI/learn/state.json'))['job']['at'])")" = "$job" ] || fail "начал сначала"
ask '"stop"' > /dev/null
wait_for 'phase=rest.*last=Обучение остановлено' 20

echo "--- человек велел забыть разговор: выученное на нём выключается"
echo good > /tmp/learn-mode
id=$(python3 -c "import json; print(json.load(open('$LORA/active.json'))['lessons'][0])")
grep -v "\"id\": $id," $AI/talks.jsonl > /tmp/t; echo "{\"id\": $id, \"mark\": \"forgotten\"}" >> /tmp/t; cat /tmp/t > $AI/talks.jsonl; quiet_now
wait_for 'learned_at=0.*Вы попросили забыть' 40
[ -z "$(ls $LORA/*.gguf 2>/dev/null)" ] || fail "выученное осталось на диске"
sleep 2; if server | grep -q -- --lora; then fail "модель всё ещё помнит"; fi

echo "--- само учится заново без забытого, потом возвращается назад"
wait_for 'last=Модель выучила ваши примеры' 90
if grep -q "вопрос $id<\|ответ $id<" /tmp/learn-rows; then fail "забытое попало в примеры"; fi
ask '"back"' | grep -q 'learned_at=0' || fail "не вернулась исходная"
sleep 3; if server | grep -q -- --lora; then fail "после возврата работает выученное"; fi

echo "--- надстройка испорчена: модель работает без неё"
su agos-agent -s /bin/sh -c "umask 027; echo -n broken > $LORA/9.gguf; echo '{\"file\":\"9.gguf\",\"base\":\"Qwen3.5-2B-UD-Q4_K_XL.gguf\",\"at\":9,\"lessons\":[1]}' > $LORA/active.json"
wait_for 'learned_at=0.*С выученным модель не запустилась' 60
[ -n "$(pgrep -u agos-llm -f llama-server)" ] || fail "модель не поднялась"
if grep -q -e 'вопрос [0-9]' -e 'ответ [0-9]' /tmp/learn.log; then fail "разговор попал в журнал"; fi
echo "Самообучение проверено"
