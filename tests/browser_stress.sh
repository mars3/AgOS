#!/bin/sh
# Опыт: долгая работа на тяжёлых сайтах. $VARIANT: full, noa11y, nodark, plain.
exec > /out/drive.log 2>&1
shot() { grim "/out/shots/$VARIANT-$1.png"; }
busy() { awk '/^cpu /{print $2+$3+$4+$7+$8}' /proc/stat; }
export DBUS_SESSION_BUS_ADDRESS=unix:path=$XDG_RUNTIME_DIR/agos-browser/bus
name() { dbus-send --session --print-reply --dest=org.freedesktop.DBus / org.freedesktop.DBus.ListNames 2>/dev/null | sed -n 's/.*"\(org\.mozilla\.[^"]*\)".*/\1/p' | head -1; }
b=/usr/bin/agos-browser
wtype -s 2000000 -k Shift_L &
$b > /tmp/browser.log 2>&1 &
sleep 12; n=$(name); o=/$(echo "${n%.*}" | tr . /)/Remote; echo "имя $n объект $o"
ping() { dbus-send --session --print-reply --reply-timeout=60000 --dest="$n" "$o" org.freedesktop.DBus.Properties.GetAll string:"${n%.*}" 2>&1; }
ping
( while :; do a=$(date +%s%N); ping > /dev/null; z=$(date +%s%N); echo $(( (z - a) / 1000000 )); sleep 0.1; done ) > /tmp/lat &
mon=$!
i=0
for u in https://www.youtube.com/ https://www.nur.kz/ https://ru.wikipedia.org/wiki/Казахстан https://tengrinews.kz/ https://www.zakon.kz/ https://github.com/mozilla-firefox/firefox https://www.olx.kz/ https://www.bbc.com/russian https://www.kinopoisk.ru/ https://www.openstreetmap.org/ https://habr.com/ru/ https://www.reddit.com/ https://krisha.kz/ https://2gis.kz/almaty; do
	i=$((i + 1)); c=$(busy); : > /tmp/lat
	a=$(date +%s%N); timeout 60 $b "$u"; echo "передача $? $(( ($(date +%s%N) - a) / 1000000 )) мс"
	sleep 7; for k in 1 2 3 4 5 6; do wtype -k Next; sleep 0.5; done; sleep 3
	echo "$VARIANT $u процессор $(( $(busy) - c )) худший отклик $(sort -n /tmp/lat | tail -1) мс, замеров $(wc -l < /tmp/lat)"
	shot $(printf %02d $i)
done
free -m; ps -o pid,rss,time,comm -A --sort=-time | head -20
kill $mon
c=$(busy); sleep 20; echo "$VARIANT покой 20 с: процессор $(( $(busy) - c ))"
echo "закрываю окно"; a=$(date +%s%N); wlrctl toplevel close app_id:agos-browser; sleep 1; wtype -k Return
sleep 0.3; ( timeout 60 $b https://example.com/ >> /tmp/browser.log 2>&1; echo "второй кончился $?" ) &
while pgrep -x firefox-esr | grep -q . && [ $(( $(date +%s%N) - a )) -lt 20000000000 ]; do ps -o pid,etimes,comm -C firefox-esr | tr '\n' ';'; echo; wlrctl toplevel list; sleep 2; done
shot 20-reopen
pkill -9 firefox-esr; sleep 3; $b > /dev/null 2>&1 &
sleep 12; main=$(pgrep -o firefox-esr); echo "останавливаю $main"; kill -STOP "$main"
$b https://example.com/ >> /tmp/browser.log 2>&1 &
sleep 45; wlrctl toplevel list; shot 21-hung
pkill -9 firefox-esr; sleep 3
$b > /dev/null 2>&1 & sleep 0.7; $b https://example.com/ >> /tmp/browser.log 2>&1 &
sleep 12; wlrctl toplevel list; shot 22-double
grep -v '^\[' /tmp/browser.log | cut -c1-300 | sort | uniq -c | sort -rn | head -40
echo "проверка дошла до конца"
labwc --exit
