#!/bin/sh
# Обучение модели от списка пар до возврата (ADR 0043) с подставной моделью и готовыми слоями. Настоящее обучение в tests/learn_probe.
# Работает от root внутри контейнера, где есть пользователи AgOS и собраны agos, agos-llm, agos-learn, agos-journal, agos-broker.
set -eu
repo=$(cd "$(dirname "$0")/.." && pwd)
install -m 0755 "$repo/tests/learn_fake.py" /usr/bin/llama-server
install -D -m 0644 "$repo/agent/learn.py" /usr/share/agos/learn.py
cp "$repo/agent/exam.json" /tmp/exam.json
AI=/var/agos/ai LORA=/var/agos/models/lora BOX=/tmp/learn-home
rm -rf $AI/learn $LORA $AI/talks* $BOX
mkdir -p /run/agos /var/agos/models/llm /usr/share/applications
install -d -o agos-agent -g agos-agent $AI
install -d -o agos -g agos $BOX
cp "$repo/browser/agos-browser.desktop" /usr/share/applications/
cp "$repo/agent/model.json" /var/agos/models/llm/
truncate -s "$(python3 -c "import json; print(json.load(open('$repo/agent/model.json'))['size_bytes'])")" /var/agos/models/llm/Qwen3.5-2B-UD-Q4_K_XL.gguf

run() { su agos -s /bin/sh -c 'HOME='$BOX' exec /usr/bin/agos учёба "$@"' sh "$@" 2>&1 || true; }
fail() { echo "ОШИБКА: $1"; run; tail -n 20 /tmp/learn.log /tmp/llm.log; exit 1; }
says() { want=$1; shift; got=$(run "$@"); echo "$got" | grep -q -- "$want" || fail "agos учёба $*: ждали «$want», получили «$got»"; }
wait_for() { n=0; until run | grep -q -- "$1"; do n=$((n + 1)); [ $n -lt "${2:-60}" ] || fail "не дождались $1"; sleep 1; done; echo "есть: $1"; }
talks() { python3 -I - "$@" <<'P'
import json, sys
first, last, mark = int(sys.argv[1]), int(sys.argv[2]), sys.argv[3]
with open("/var/agos/ai/talks.jsonl", "a") as f:
    for i in range(first, last):
        f.write(json.dumps({"id": i, "messages": [{"role": "user", "content": f"вопрос {i}"}, {"role": "assistant", "content": f"ответ {i}"}], "tools": ["open_app"] if i % 2 else [], "short": True}) + "\n")
        f.write(json.dumps({"id": i, "mark": mark}) + "\n")
P
quiet_now; }
quiet_now() { chown agos-agent:agos-agent $AI/talks.jsonl; chmod 600 $AI/talks.jsonl; touch -d "$(date -d @$(($(date +%s) - 7200)) '+%Y-%m-%d %H:%M:%S')" $AI/talks.jsonl; }
server() { tr '\0' ' ' < "/proc/$(pgrep -u agos-llm -f llama-server | head -n 1)/cmdline"; }
serves() { n=0; until server 2>/dev/null | grep -q -- "$1"; do n=$((n + 1)); [ $n -lt 20 ] || fail "модель запущена не так: $(server)"; sleep 1; done; }
bare() { n=0; until server 2>/dev/null | grep -q -- --model && ! server | grep -q -- --lora; do n=$((n + 1)); [ $n -lt 20 ] || fail "$1"; sleep 1; done; }
# Готовый слой, как его подписал бы learn.py.
layer() { pack=$(sed -n '1s/.*"pack":\([0-9]*\).*/\1/p' "$BOX/Обучение/pairs.jsonl"); echo "GGUF agos-pack-$pack $1" > "$BOX/Обучение/layer.gguf"; }

/usr/libexec/agos-journal > /tmp/journal.log 2>&1 & journal=$!
sleep 1
/usr/libexec/agos-broker > /tmp/broker.log 2>&1 & broker=$!
/usr/libexec/agos-llm > /tmp/llm.log 2>&1 & llm=$!
/usr/libexec/agos-learn > /tmp/learn.log 2>&1 & learn=$!
trap 'kill $llm $learn $broker $journal 2>/dev/null || true' EXIT
sleep 2

echo "--- служба не root, без сети, чужих не слушает, выученное закрыто"
[ "$(awk '/^Uid/ {print $2}' /proc/$learn/status)" = "$(id -u agos-agent)" ]
[ "$(awk '/^CapEff/ {print $2}' /proc/$learn/status)" = 0000000000000000 ]
[ "$(tail -n +3 /proc/$learn/net/dev | wc -l)" = 1 ]
if su agos-llm -s /bin/sh -c 'python3 -I -c "import socket; socket.socket(socket.AF_UNIX).connect(\"/run/agos/learn.sock\")"' 2>/dev/null; then fail "сокет открыт не только человеку"; fi
if su agos -s /bin/sh -c "ls $LORA" 2>/dev/null; then fail "выученное открыто другим"; fi

echo "--- в список идёт только то, что человек назвал верным"
talks 500 560 good
says 'Верных пар пока нет' список
talks 1000 1010 praise
says 'Верных пар 10, для обучения нужно 40'
says 'Пока верных пар 10' собери
says 'Пара добавлена' добавь 'вопрос свой' 'ответ свой'
says 'ответ:   ответ свой' список
says 'Похоже на пароль' добавь 'мой пароль' 'кот'
says 'Пара убрана' убери 1003
if run список | grep -q 'вопрос 1003$'; then fail "убранная пара осталась"; fi
id=$(run список | grep -B1 'вопрос свой' | head -n 1 | cut -d' ' -f1)
says 'Пара убрана' убери "$id"
if grep -q 'вопрос свой' $AI/learn/own.jsonl; then fail "своя пара осталась на диске"; fi

echo "--- набор для обучения: видно ровно то, что в списке, проверочных пар в нём нет"
talks 1010 1060 praise
says 'Папка «Обучение» готова' собери
rows="$BOX/Обучение/pairs.jsonl"
[ -s "$BOX/Обучение/learn.py" ] && [ "$(stat -c %U "$rows")" = agos ] || fail "папка не собрана"
run список > /tmp/learn-list
python3 -I - "$rows" /tmp/learn-list <<'P' || fail "набор не совпал со списком"
import json, re, sys
head, *rows = [json.loads(l) for l in open(sys.argv[1])]
listed = re.findall(r"^\d+(  только для проверки)?\n  просьба: (.*)$", open(sys.argv[2]).read(), re.M)
teach = {q for check, q in listed if not check}
assert {r["prompt"].removeprefix("PROMPT ") for r in rows if "answer" in r} == teach and head["pairs"] == len(teach) and len(listed) == 59
assert sum("answer" not in r for r in rows) >= 20
P

echo "--- само ничего не включается, чужой файл не принимается"
sleep 2; says 'Модель работает без слоя'
echo "GGUF agos-pack-1 good" > "$BOX/Обучение/layer.gguf"; says 'не на последнем наборе' принеси
echo "agos-pack-1 good" > "$BOX/Обучение/layer.gguf"; says 'Это не слой' принеси
says 'Слоя ещё нет' включи

echo "--- слой хуже, не лучше или битый: не включается"
for m in forgetful:разучилась same:'не помог' broken:'не запустилась'; do
	layer "${m%%:*}"; says 'Слой проверяется' принеси
	wait_for "${m#*:}" 90
	sleep 1; [ -z "$(ls $LORA)" ] || fail "негодный слой остался на диске"
done

echo "--- проверку можно остановить"
layer slow; says 'Слой проверяется' принеси; says 'Один слой уже проверяется' принеси
su agos -s /bin/sh -c "python3 -I -c 'import socket; s = socket.socket(socket.AF_UNIX); s.connect(\"/run/agos/learn.sock\"); s.sendall(b\"\\\"stop\\\"\\n\"); s.recv(9)'"
wait_for 'Проверка слоя остановлена' 20

echo "--- хороший слой включается, и в журнале видно, из скольких примеров"
pairs=$(python3 -c "import json; print(json.loads(open('$rows').readline())['pairs'])")
sleep 1; layer good; says 'Слой проверяется' принеси
wait_for "Слой включён, примеров в нём: $pairs" 60
serves "--lora $LORA/"
[ "$(stat -c '%U:%G %a' $LORA/*.gguf)" = "agos-agent:agos-llm 640" ] || fail "права слоя"
su agos -s /bin/sh -c /usr/bin/agos-log | grep '"tool":"model.learned"' | grep -q "\"object\":\"$pairs\"" || fail "в журнале нет записи"

echo "--- журнал не отвечает: новый слой не включается, прежний работает"
kept=$(ls $LORA/*.gguf)
kill $broker; wait $broker 2>/dev/null || true
layer best; says 'Слой проверяется' принеси
wait_for 'Журнал не отвечает' 60
sleep 1; [ "$(ls $LORA/*.gguf)" = "$kept" ] || fail "прежний слой пропал"
/usr/libexec/agos-broker >> /tmp/broker.log 2>&1 & broker=$!

echo "--- новый и предыдущий, выключатель"
sleep 1; says 'Слой проверяется' принеси
n=0; until [ "$(ls $LORA/*.gguf | wc -l)" = 2 ] && ! run | grep -q 'Слой проверяется'; do n=$((n + 1)); [ $n -lt 60 ] || fail "нет двух слоёв"; sleep 1; done
new=$(python3 -c "import json; print(json.load(open('$LORA/active.json'))['file'])")
serves "$new"
says 'Включён предыдущий слой' назад; serves "$(basename "$kept")"
says 'Включён предыдущий слой' назад; serves "$new"
says 'Слой выключен' выключи; bare "выключенный слой работает"
[ "$(ls $LORA/*.gguf | wc -l)" = 2 ] || fail "выключение стёрло файл"
says 'Слой включён' включи; serves "$new"

echo "--- человек велел забыть разговор: слои, где он был, стираются"
id=$(python3 -c "import json; print(json.load(open('$LORA/active.json'))['lessons'][0])")
grep -v "\"id\": $id," $AI/talks.jsonl > /tmp/t; echo "{\"id\": $id, \"mark\": \"forgotten\"}" >> /tmp/t; cat /tmp/t > $AI/talks.jsonl; quiet_now
wait_for 'Вы попросили забыть' 40
[ -z "$(ls $LORA)" ] || fail "выученное осталось на диске"
bare "модель всё ещё помнит"
says 'который вы просили забыть' принеси

echo "--- слой испорчен: модель работает без него"
su agos-agent -s /bin/sh -c "umask 027; echo -n broken > $LORA/9.gguf; echo '{\"file\":\"9.gguf\",\"base\":\"Qwen3.5-2B-UD-Q4_K_XL.gguf\",\"at\":9,\"lessons\":[1]}' > $LORA/active.json"
wait_for 'С выученным модель не запустилась' 60
[ -n "$(pgrep -u agos-llm -f llama-server)" ] || fail "модель не поднялась"
says 'стёрто' сотри
[ -z "$(ls $LORA)" ] || fail "после стирания что-то осталось"
if grep -q -e 'вопрос [0-9]' -e 'ответ [0-9]' /tmp/learn.log; then fail "разговор попал в журнал службы"; fi
echo "--- подключённый ИИ предлагает и настраивает, принимает только человек"
talk() { su agos-agent -s /bin/sh -c 'python3 -I -c "import socket,sys;s=socket.socket(socket.AF_UNIX);s.connect(\"/run/agos/learn.sock\");s.sendall((sys.argv[1]+chr(10)).encode());print(s.makefile().readline())" "$1"' sh "$1"; }
talk '{"offer":{"ask":"громче","answer":"Сделано.","by":"Claude Code (MCP)"}}' | grep -q '"by":"Claude Code (MCP)"' || fail "предложенная пара не видна"
talk '{"accept":0}' | grep -q 'решает только человек' || fail "ИИ принял свой же пример"
talk '"pack"' | grep -q 'решает только человек' || fail "ИИ начал обучение"
talk '{"harness":{"instructions":"Отвечай на ты"}}' | grep -q 'Отвечай на ты' || fail "настройка не записалась"
[ "$(stat -c %U $AI/learn/harness.json)" = agos-agent ] || fail "настройку читает не только служба"
says 'Claude Code' список
says 'Приняты' прими все
run список | grep -q 'предложил' && fail "принятая пара осталась в очереди"
echo "Обучение модели проверено"
