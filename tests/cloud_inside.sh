#!/bin/sh
# Внешние агенты целиком: настоящий magpie, настоящие службы, поддельный сервис ИИ.
# Запускается от root внутри контейнера: tests/cloud_alpine.sh. Нужны python3, nsenter, curl.
set -eu
repo=$(cd "$(dirname "$0")/.." && pwd)
log=/tmp/vendor.log
: > $log
chmod 666 $log
as_human() { su agos -s /bin/sh -c "$1"; }
client() { as_human "python3 $repo/tests/cloud_client.py $1"; }
fail() { echo "ОШИБКА: $*"; exit 1; }
want() { case "$1" in *"$2"*) echo "ок: $2" ;; *) fail "нет «$2» в ответе: $1" ;; esac; }

data=/var/agos/cloud
install -d -m 0755 /var/agos /run/agos
install -d -m 0700 -o agos-cloud -g agos-cloud $data
install -d -m 0700 -o agos-journal -g agos-journal /var/agos/journal
chmod o+x /home/agos
install -d -m 2775 -o agos-tools -g agos /home/agos/Заметки /home/agos/Агенты
echo '{"agents":[{"id":"1","name":"Первый","model":"mocky/one"},{"id":"2","name":"Второй","model":"mocky/two"}],"hosts":{"mocky":"mocky.example"},"servers":[{"id":"weather.example","name":"Погода","url":"http://127.0.0.1:9911/mcp","token":"mcp-token-secret","modern":true,"tools":[{"name":"weather","about":"Погода в городе","schema":{"type":"object","properties":{"city":{"type":"string"}}}}]}]}' > $data/agents.json
chown agos-cloud $data/agents.json
# Настоящий сервис бывает только по https, поэтому поддельный подключаем командой, а не через службу.
as_cloud() { su agos-cloud -s /bin/sh -c "cd $data && env -i HOME=$data XDG_CONFIG_HOME=$data/config XDG_CACHE_HOME=$data/cache XDG_DATA_HOME=$data/data XDG_STATE_HOME=$data/state MAGPIE_NO_ACCOUNTS=1 MAGPIE_NO_KEYCHAIN=1 $*"; }
python3 $repo/tests/cloud_vendor.py $log & vendor=$!
sleep 1
as_cloud /usr/libexec/agos/magpie provider add mocky url=http://127.0.0.1:9911/v1
echo sk-very-secret | as_cloud /usr/libexec/agos/magpie provider key mocky -
as_cloud /usr/libexec/agos/magpie provider models mocky | grep -q mocky/two
kill $vendor

for s in journal tools broker cloud agent; do /usr/libexec/agos-$s & sleep 1; done
python3 -u $repo/tests/trust_robot.py yes > /tmp/cards.txt &
main=$(pgrep -o -x agos-cloud)
nsenter -t "$main" -n python3 $repo/tests/cloud_vendor.py $log &
sleep 1

echo "--- два агента"
want "$(client 'manage "\"agents\""')" 'Второй'
client 'ask 1 "Привет" > /tmp/one.txt' & a=$!
client 'ask 2 "Привет" > /tmp/two.txt' & b=$!
wait $a $b
want "$(cat /tmp/one.txt)" 'Я one. Вы спросили: Привет'
want "$(cat /tmp/two.txt)" 'Я two. Вы спросили: Привет'
grep -q '^Bearer sk-very-secret ' $log || fail "сервис не получил ключ"

echo "--- действие через службу прав"
want "$(client 'ask 1 "Создай заметку полить цветы" act')" 'Готово. Заметка'
grep -q 'Полить цветы' /home/agos/Заметки/*.txt || fail "заметки нет"
want "$(cat /tmp/cards.txt)" '"by": "Первый"'
cards=$(wc -l < /tmp/cards.txt)
want "$(client 'ask 1 "Создай заметку ещё раз"')" 'Вы спросили'
[ "$(wc -l < /tmp/cards.txt)" = "$cards" ] || fail "действие без разрешения просить"

echo "--- команда агента"
said=$(client 'ask 1 "Выполни команду" act')
want "$said" '$ echo след'
want "$said" 'Мне пришло: Код ошибки'
want "$said" 'след.txt'
[ -s /home/agos/Агенты/след.txt ] || fail "команда не записала файл"
case "$said" in *root:*|*Заметка*) fail "команда видит лишнее: $said" ;; esac

echo "--- чужой сервер MCP"
want "$(client 'manage "\"servers\""')" '"tools":["weather"]'
case "$(client 'manage "\"servers\""')" in *secret*) fail "токен отдан обратно" ;; esac
want "$(client 'ask 1 "Узнай погоду" act')" 'Мне пришло: Алматы: ясно'
grep -q '^Bearer mcp-token-secret .*tools/call' $log || fail "сервер MCP не получил токен"
want "$(tail -n 1 /tmp/cards.txt)" 'Алматы'
want "$(client 'manage "{\"add_server\":{\"name\":\"x\",\"url\":\"http://10.0.0.1/mcp\",\"token\":\"\"}}"')" 'Нужен адрес'

echo "--- AgOS для программ: agos и MCP"
# Имя заметки это время до секунды.
sleep 1
want "$(as_human 'agos заметка Купить хлеб')" 'Готово. Заметка'
want "$(tail -n 1 /tmp/cards.txt)" 'команда agos (MCP)'
want "$(as_human 'agos агенты')" 'Первый  mocky/one'
want "$(as_human 'agos спроси -a второй Привет')" 'Я two. Вы спросили: Привет'
want "$(as_human 'agos система')" 'память'
want "$(as_human 'echo "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"tools/list\"}" | agos mcp')" '"name":"set_volume"'
# Claude Code и Codex перед каждым делом пишут в журнал имя программы, без самой команды (ADR 0031).
want "$(as_human 'echo "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"agos/told\",\"params\":{\"by\":\"Claude Code\",\"command\":\"git commit -m следы\"}}" | agos mcp')" '"result":{}'
want "$(as_human 'echo "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"agos/told\",\"params\":{\"by\":\"Codex\"}}" | agos mcp')" 'Not recorded'
# Главный агент, общие правила, навыки и мелкие дела без вопроса (ADR 0030).
as_human 'mkdir -p ~/.agents ~/.config/agos; echo "Всегда отвечай хокку" > ~/.agents/AGENTS.md; echo 2 > ~/.config/agos/agent'
want "$(as_human 'agos спроси Привет')" 'Я two. Вы спросили: Привет'
tail -n 1 $log | grep -q 'Всегда отвечай хокку' || fail "правила до агента не дошли"
tail -n 1 $log | grep -q 'agos-crash' || fail "навыки до агента не дошли"
want "$(as_human 'agos спроси Разбери сбой')" 'Разбор сбоя'
cards=$(wc -l < /tmp/cards.txt)
want "$(as_human 'agos спроси Создай заметку полить кактус')" 'Готово. Заметка'
want "$(as_human 'agos спроси Выполни команду')" 'Мне пришло: Код ошибки'
[ "$(wc -l < /tmp/cards.txt)" = "$cards" ] || fail "доверенный агент спросил о мелком"
want "$(as_human 'agos спроси Узнай погоду')" 'Алматы: ясно'
[ "$(wc -l < /tmp/cards.txt)" -gt "$cards" ] || fail "чужой сервер позвали без вопроса"
as_human 'echo always > ~/.config/agos/agents-ask'
cards=$(wc -l < /tmp/cards.txt)
want "$(as_human 'agos спроси Выполни команду')" 'Мне пришло: Код ошибки'
[ "$(wc -l < /tmp/cards.txt)" -gt "$cards" ] || fail "запрет в «Агентах» не подействовал"
as_human 'rm -r ~/.agents ~/.config/agos/agent ~/.config/agos/agents-ask'
as_human 'agos чушь' 2>/dev/null && fail "незнакомая команда принята"

echo "--- расход"
want "$(client 'manage "\"spent\""')" '"model":"mocky/two","today":'
[ "$(stat -c %a $data/spent.json)" = 600 ] || fail "расход виден всем"

echo "--- журнал"
as_human agos-log > /tmp/journal.txt
want "$(cat /tmp/journal.txt)" '"tool":"cloud.send","object":"mocky/one"'
want "$(cat /tmp/journal.txt)" '"tool":"cli.run","object":"echo"'
want "$(cat /tmp/journal.txt)" '"actor":"outside","tool":"cli.told","object":"git","level":2,"decision":"told","note":"Claude Code (MCP)"'
want "$(cat /tmp/journal.txt)" '"tool":"mcp.call","object":"weather.example/weather"'
if grep -q -e Привет -e secret -e след -e Алматы /tmp/journal.txt; then fail "в журнале лишнее"; fi

echo "--- границы"
curl --noproxy '*' -s -o /dev/null -m 3 http://127.0.0.1:3425/v1/models && fail "шлюз виден всем программам"
nsenter -t "$main" -n curl --noproxy '*' -s -o /dev/null -m 3 http://127.0.0.1:3425/v1/models || fail "шлюз не работает"
nsenter -t "$main" -n curl -s -o /dev/null -m 5 -x http://127.0.0.1:3128 https://usemagpie.ai && fail "наружу пускают к чужому узлу"
nsenter -t "$main" -n curl --noproxy '*' -s -o /dev/null -m 3 http://1.1.1.1 && fail "сеть открыта мимо прокси"
for who in agos agos-agent; do
	su $who -s /bin/sh -c "ls $data" 2>/dev/null && fail "$who видит ключи"
done
as_human 'python3 -c "import socket; socket.socket(socket.AF_UNIX).connect(\"/run/agos-cloud/chat.sock\")"' 2>/dev/null && fail "человек спрашивает мимо журнала"
for p in $(pgrep -x agos-cloud) $(pgrep -x magpie); do
	grep -q '^CapEff:.*0000000000000000$' /proc/$p/status || fail "у процесса $p есть права root"
	[ "$(awk '/^Uid/ {print $2}' /proc/$p/status)" = "$(id -u agos-cloud)" ] || fail "процесс $p не от agos-cloud"
done
grep VmRSS /proc/"$(pgrep -x magpie)"/status

echo "--- отключение"
client 'manage "{\"remove\":{\"id\":\"1\"}}"'
grep -rq very-secret $data || fail "ключ стёрт раньше времени"
want "$(client 'manage "{\"remove\":{\"id\":\"2\"}}"')" '{"agents":[]}'
want "$(client 'manage "{\"remove_server\":{\"id\":\"weather.example\"}}"')" '{"servers":[]}'
if grep -rlq token-secret $data; then fail "токен сервера MCP остался на диске"; fi
if grep -rlq very-secret $data; then fail "ключ остался на диске: $(grep -rl very-secret $data)"; fi
pgrep -x magpie && fail "magpie работает без агентов"
want "$(client 'ask 1 "Ты тут?"')" 'СБОЙ: Этот агент больше не подключён'

echo "--- неверный ключ"
said=$(client 'manage "{\"connect\":{\"vendor\":\"deepseek\",\"key\":\"sk-wrong-key-123\"}}"')
if [ "${AGOS_ONLINE:-1}" = 1 ]; then want "$said" 'не принял ключ'; else want "$said" 'не отвечает'; fi
[ ! -s $data/hosts ] || fail "узел остался открыт"
if grep -rlq sk-wrong-key $data; then fail "неверный ключ остался на диске"; fi
want "$(client 'manage "{\"connect_other\":{\"url\":\"http://192.168.1.1/v1\",\"key\":\"k\"}}"')" 'Нужен адрес'
echo "внешние агенты: всё сошлось"
