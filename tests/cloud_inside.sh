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
install -d -m 2775 -o agos-tools -g agos /home/agos/Заметки
echo '{"agents":[{"id":"1","name":"Первый","model":"mocky/one"},{"id":"2","name":"Второй","model":"mocky/two"}],"hosts":{"mocky":"mocky.example"}}' > $data/agents.json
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

echo "--- журнал"
as_human agos-log > /tmp/journal.txt
want "$(cat /tmp/journal.txt)" '"tool":"cloud.send","object":"mocky/one"'
if grep -q -e Привет -e secret /tmp/journal.txt; then fail "в журнале лишнее"; fi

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
