#!/bin/sh
# Опыт: сколько процессора тратит каждая наша добавка. Варианты по кругу на одной машине.
exec > /out/drive.log 2>&1
busy() { awk '/^cpu /{print $2+$3+$4+$7+$8}' /proc/stat; }
b=/usr/bin/agos-browser
wtype -s 2000000 -k Shift_L &
for round in 1 2 3; do for v in nodark full try; do
	case $v in noa11y|plain) echo 'exit 1' > /tmp/a11y.sh ;; *) cat /tmp/a11y.real > /tmp/a11y.sh ;; esac
	case $v in full) cat /tmp/new.ja ;; try) cat /tmp/try.ja ;; *) cat /tmp/old.ja ;; esac > /tmp/omni.now
	# Свежий профиль, чтобы кэш не помогал следующему.
	rm -rf "$HOME/.local/share/agos-browser"
	$b > /dev/null 2>&1 &
	sleep 9
	for u in https://www.nur.kz/ https://ru.wikipedia.org/wiki/Казахстан https://tengrinews.kz/ https://github.com/mozilla-firefox/firefox https://habr.com/ru/; do
		n=$(echo "$u" | tr -dc a-z | cut -c6-14); c=$(busy); timeout 60 $b "$u"
		sleep 5; for k in 1 2 3 4 5 6 7 8; do wtype -k Next; sleep 0.3; done; sleep 1
		echo "ЗАМЕР $VARIANT $v $u $(( $(busy) - c ))"
		[ "$round" != 1 ] || grim "/out/shots/$VARIANT-$v-$n.png"
	done
	wlrctl toplevel close app_id:agos-browser; sleep 2; wtype -k Return; sleep 2; pkill -9 bwrap; sleep 2
done; done
echo "проверка дошла до конца"
labwc --exit
