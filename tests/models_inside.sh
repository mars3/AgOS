#!/bin/sh
# Скачивание и смена локальной модели (ADR 0032). Работает от root внутри контейнера, где уже есть
# пользователи AgOS, agos-llm и agos-models запущены, а в списке стоят модели good, other, broken и huge.
set -eu
ask() { su agos -s /bin/sh -c "python3 -I -c '
import json, socket, sys
s = socket.socket(socket.AF_UNIX); s.connect(\"/run/agos/models.sock\")
s.sendall(sys.argv[1].encode() + b\"\\n\")
v = json.loads(s.makefile().readline())
r = v[\"running\"]
print(\"choice=\" + v[\"choice\"], \"ready=\" + \",\".join(v[\"ready\"]), \"loading=\" + str(bool(v[\"loading\"])), \"runs=\" + r[\"name\"].replace(\" \", \"_\"), \"for=\" + r[\"choice\"], \"fell=\" + str(r[\"fell\"]), \"fast=\" + str(r[\"speed\"] > 0), \"trouble=\" + v[\"trouble\"])
' '$1'"; }
fail() { echo "ОШИБКА: $1: $(ask '"state"')"; tail -n 20 /tmp/llm.log /tmp/models.log; exit 1; }
wait_for() {
	n=0
	until ask '"state"' | grep -q -- "$1"; do
		n=$((n + 1))
		[ $n -lt "${2:-60}" ] || fail "не дождались $1"
		sleep 1
	done
	echo "есть: $1"
}

echo "--- служба моделей не root, чужих не слушает"
pid=$(pidof agos-models)
[ "$(awk '/^Uid/ {print $2}' "/proc/$pid/status")" = "$(id -u agos-models)" ]
[ "$(awk '/^CapEff/ {print $2}' "/proc/$pid/status")" = 0000000000000000 ]
if su agos-agent -s /bin/sh -c 'python3 -I -c "import socket; socket.socket(socket.AF_UNIX).connect(\"/run/agos/models.sock\")"' 2>/dev/null; then fail "сокет открыт не только человеку"; fi

echo "--- чего делать нельзя"
ask '{"get":{"id":"huge"}}' | grep -q 'не хватит памяти' || fail "взялся за модель, которой мало памяти"
ask '{"get":{"id":"../../etc"}}' | grep -q 'в списке нет' || fail "модель не из списка"
ask '{"use":{"id":"good"}}' | grep -q 'ещё не скачана' || fail "включил то, чего нет"

echo "--- подменённый файл"
ask '{"get":{"id":"broken"}}' > /dev/null
wait_for 'trouble=Файл пришёл не тот'
ask '"state"' | grep -q 'choice= ready= loading=False' || fail "подменённый файл остался"
[ -z "$(find /var/agos/models/extra/broken -type f)" ] || fail "подменённый файл лежит на диске"

echo "--- файл верный, но это не модель: отвечает встроенная"
ask '{"get":{"id":"other"}}' > /dev/null
wait_for 'choice=other ready=other loading=False .*for=other fell=True'

echo "--- настоящая модель"
ask '{"get":{"id":"good"}}' > /dev/null
wait_for 'choice=good .*runs=Good for=good fell=False fast=True' 600
tr '\0' ' ' < "/proc/$(pgrep -f 'llama-server --model' | head -n 1)/cmdline" | grep -q /var/agos/models/extra/good/ || fail "работает не та модель"
[ "$(pgrep -f 'llama-server --model' | wc -l)" = 1 ] || fail "прежняя модель осталась в памяти"
python3 -I -c 'import json
m = json.load(open("/var/agos/models/measured.json"))
assert any(x["id"] == "good" and x["speed"] > 0 and x["memory_mb"] > 0 and x["context"] >= 4096 for x in m), m' || fail "замер не записан"

echo "--- после перезагрузки включается сама"
pkill -x agos-llm; sleep 2
[ -z "$(pgrep -f 'llama-server --model')" ] || fail "модель пережила свою службу"
rm -f /run/agos/llm.json
/usr/libexec/agos-llm >> /tmp/llm.log 2>&1 &
wait_for 'choice=good .*runs=Good for=good fell=False fast=True' 300
[ -z "${AFTER_REBOOT:-}" ] || sh -c "$AFTER_REBOOT"

echo "--- удалить: снова встроенная"
ask '{"remove":{"id":"good"}}' > /dev/null
wait_for 'choice= ready=other .*for= fell=False'
[ ! -e /var/agos/models/extra/good ] || fail "файлы остались"

echo "--- на диске нет места: модель живёт в памяти, а после выключения скачивается снова"
restart() { pkill -x agos-models; sleep 1; /usr/libexec/agos-models >> /tmp/models.log 2>&1 & }
mount -t tmpfs -o size=8m,mode=0755 small /var/agos/models/extra
mkdir -p /run/agos-models
mount -t tmpfs -o nosuid,nodev,noexec,mode=0755,size=40% agos-models /run/agos-models
chown agos-models:agos-models /run/agos-models
restart
wait_for 'choice= ready= '
ask '{"get":{"id":"good"}}' > /dev/null
wait_for 'choice=good .*runs=Good for=good fell=False fast=True' 600
pid=$(pgrep -f 'llama-server --model' | head -n 1)
tr '\0' ' ' < "/proc/$pid/cmdline" | grep -q 'model /run/agos-models/good/.*--load-mode mmap' || fail "модель не в памяти"
grep -E 'VmHWM|RssAnon|RssFile|RssShmem' "/proc/$pid/status"
# Как после выключения: выбор на диске остался, памяти нет.
pkill -x agos-llm; sleep 2
rm -r /run/agos-models/good /run/agos/llm.json
/usr/libexec/agos-llm >> /tmp/llm.log 2>&1 &
restart
wait_for 'choice=good ready=good .*runs=Good for=good fell=False fast=True' 600
ask '{"remove":{"id":"good"}}' > /dev/null
wait_for 'choice= ready= .*for= fell=False'
pkill -x agos-models; sleep 1
umount /run/agos-models /var/agos/models/extra
echo "Смена модели проверена"
