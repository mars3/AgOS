# Выполняется внутри контейнера Alpine, см. tests/browser_alpine.sh
apk add --no-cache -q firefox-esr icu-data-full font-liberation gtk+3.0-lang adwaita-icon-theme bubblewrap dbus \
	labwc mesa-dri-gallium mesa-egl mesa-gles grim wtype python3 gcc musl-dev rsvg-convert procps-ng wlrctl
mkdir -p /work /usr/share/fonts/exo2
cp /repo/shell/fonts/*.ttf /usr/share/fonts/exo2/; fc-cache
cp /out/ru.xpi /out/darkreader.tgz /work/
gcc -shared -fPIC -O2 -Wall -Werror -o /work/typing.so /repo/browser/typing.c
for s in 16 22 24 32 48 64 128 192 256 384; do rsvg-convert -w $s -h $s /repo/browser/icon.svg -o /work/$s.png; done
/repo/browser/install.sh / /work
# Прошлый образ, в котором тёмного режима ещё не было: браузер той же версии без дополнения.
omni=/usr/lib/firefox-esr/browser/omni.ja
cp $omni /tmp/new.ja; cp /usr/share/agos/browser/build /tmp/new.build
python3 - $omni <<'P'
import json, sys
from pathlib import Path
sys.path.insert(0, "/repo/build")
from browser import read_jar, write_jar
path, files = Path(sys.argv[1]), []
for name, body in read_jar(path):
    if name.endswith("/built_in_addons.json"):
        known = json.loads(body)
        known["builtins"] = [a for a in known["builtins"] if "agos" not in a["addon_id"]]
        body = json.dumps(known).encode()
    files.append((name, body))
write_jar(path, files)
P
echo old > /usr/share/agos/browser/build
adduser -D -u 1000 agos
install -d -m 700 -o agos /run/user/1000
mkdir -p /www; cd /www
cat > index.html <<'H'
<!doctype html><meta charset=utf-8><title>Проверка браузера</title>
<h1>Здравствуй, мир</h1><p>Обычный сайт: Қазақша, русский, English. 😀</p>
<input placeholder="Поле сайта"> <button>Кнопка сайта</button> <input type=file>
H
echo "данные файла" > file.bin
# Без своей тёмной темы, стиль с чужого адреса. Со своей тёмной темой.
echo '<!doctype html><meta charset=utf-8><title>Светлый сайт</title><link rel=stylesheet href=http://localhost:8000/far.css><h1>Светлый сайт</h1><p class=box>Стиль с чужого адреса</p>' > plain.html
echo 'body { background: #fff; color: #222 } .box { background: #ffe9b0; padding: 20px }' > far.css
echo '<!doctype html><meta charset=utf-8><title>Сайт с темой</title><style>:root { color-scheme: light dark } body { background: #f0fff0; color: #111; transition: background .3s } @media (prefers-color-scheme: dark) { body { background: #102030; color: #eee } }</style><h1>Сайт со своей тёмной темой</h1>' > own.html
# Сообщает, что сайт видит о движении: по журналу сервера.
cat > motion.html <<'H'
<!doctype html><meta charset=utf-8><title>Движение</title>
<style>@keyframes a { to { opacity: .5 } } #x { animation: a 100s infinite }</style><p id=x>Движется</p>
<script>setTimeout(() => fetch('/motion-' + location.hash.slice(1) + '-' + matchMedia('(prefers-reduced-motion: reduce)').matches + '-' + getComputedStyle(x).animationIterationCount), 2000)</script>
H
python3 -m http.server -b 127.0.0.1 8000 > /tmp/http.log 2>&1 &
# Видеокарты здесь нет: пустые устройства показывают только, что браузер их получает.
mkdir -p /run/agos; echo /lib:/usr/local/lib:/usr/lib > /run/agos/ld.path
for part in 0 ctl -modeset -uvm; do [ -e /dev/nvidia$part ] || mknod -m 666 /dev/nvidia$part c 1 3; done
cat > /tmp/session <<'S'
cd; mkdir -p .local/share/agos-browser
echo 'user_pref("devtools.console.stdout.chrome", true); user_pref("devtools.console.stdout.content", true);' > .local/share/agos-browser/user.js
case $1 in old) drive=/tmp/drive-old ;; weak) drive=/tmp/drive-weak ;; theme) drive=/tmp/drive-theme ;; *) drive=/tmp/drive ;; esac
export XDG_RUNTIME_DIR=/run/user/1000 HOME=/home/agos WLR_BACKENDS=headless WLR_RENDERER=pixman WLR_LIBINPUT_NO_DEVICES=1 XKB_DEFAULT_LAYOUT=us __GLX_VENDOR_LIBRARY_NAME=nvidia
mkdir -p Документы; echo секрет > Документы/тайна.txt
# В системе программам нельзя нажимать клавиши и снимать экран. Проверке это нужно,
# поэтому из настроек убран только этот запрет.
cp -r /repo/build/files/labwc /tmp/labwc-conf
sed -i '/<privilegedInterfaces>/,/<\/privilegedInterfaces>/d' /tmp/labwc-conf/rc.xml
labwc -C /tmp/labwc-conf -s $drive > /tmp/labwc.log 2>&1
S
cat > /tmp/drive-old <<'S'
#!/bin/sh
/usr/bin/agos-browser > /dev/null 2>&1 &
sleep 10; pkill -o firefox-esr; sleep 2; labwc --exit
S
cat > /tmp/drive <<'S'
#!/bin/sh
exec > /out/drive.log 2>&1
shot() { sleep "${2:-2}"; grim "/out/shots/$1.png"; }
go() { wtype -M ctrl l -m ctrl; sleep 0.5; wtype "$1"; sleep 0.3; wtype -k Return; }
check() { what=$1; shift; if "$@"; then echo "хорошо: $what"; else echo "ПЛОХО: $what"; fi; }
no() { ! "$@"; }
# Цвет точки сайта, числом RRGGBB.
color() { grim -g "${1:-900,600} 1x1" -t ppm - | tail -c 3 | od -An -tx1 | tr -d ' \n'; }
is() { got=$(color "${2:-}"); [ "$got" = "$1" ] || { echo "цвет $got вместо $1"; return 1; }; }
b=/usr/bin/agos-browser
site=http://127.0.0.1:8000
# Клавиатура должна быть всё время, как у живого ПК: иначе первые нажатия теряются.
wtype -s 200000 -k Shift_L &
$b %u > /tmp/browser.log 2>&1 &
shot 1-newtab 12
check "окно называет себя agos-browser" sh -c 'wlrctl toplevel list | grep -q "^agos-browser: .*AgOS Web"'
check "второй запуск отдаёт адрес первому" timeout 20 $b $site/
shot 2-site 5
check "страница открылась" grep -q 'GET / ' /tmp/http.log
proc=/proc/$(pgrep -o firefox-esr); root=$proc/root
check "в домашней папке видны только загрузки" [ "$(ls -A "$root/home/agos" | tr '\n' ' ')" = ".config .local Загрузки " ]
check "закрытый драйвер NVIDIA виден" ls "$root/dev/nvidia0" "$root/dev/nvidiactl" "$root/dev/nvidia-modeset" "$root/dev/nvidia-uvm" "$root/run/agos/ld.path"
check "и его переменная" grep -q __GLX_VENDOR_LIBRARY_NAME=nvidia "$proc/environ"
check "система только для чтения" no touch "$root/usr/x" "$root/home/agos/x" 2>/dev/null
check "прав администратора нет" grep -q 'CapEff:.0000000000000000' "$proc/status"
check "страницы в песочнице" [ "$(for p in $(pgrep -f isForBrowser); do grep '^Seccomp:' /proc/$p/status; done | sort -u | tr -d '\t')" = Seccomp:2 ]
# Голосовая панель видит окно браузера на его собственной шине, и других программ на ней нет.
a11y="env DBUS_SESSION_BUS_ADDRESS=unix:path=$XDG_RUNTIME_DIR/agos-browser/a11y dbus-send --session --print-reply"
check "браузер рассказывает о кнопках" sh -c "$a11y --dest=org.a11y.atspi.Registry /org/a11y/atspi/accessible/root org.a11y.atspi.Accessible.GetChildren | grep -q /org/a11y/atspi/accessible"
timeout 20 $b $site/file.bin; shot 3-download 4
check "файл в «Загрузках»" cmp /www/file.bin "$HOME/Загрузки/file.bin"
go 127.0.0.1:8000/typed; sleep 2; go about:preferences; shot 4-preferences 5
check "файл из другой папки открывается" timeout 20 $b "file://$HOME/Документы/%D1%82%D0%B0%D0%B9%D0%BD%D0%B0.txt"; shot 5-file 3
check "открыта копия" grep -rq секрет "$HOME/.local/share/agos-browser/open"
go chrome://browser/content/aboutDialog.xhtml; shot 6-about 3
go http://127.0.0.1:1/; shot 7-error 3
wtype -M shift -k F10 -m shift; shot 8-context 2; wtype -k Escape; sleep 1
wlrctl pointer move -5000 -5000; sleep 0.3; wlrctl pointer move 1248 68; sleep 0.5; wlrctl pointer click; shot 9-menu 3; wtype -k Escape; sleep 1
wtype -M ctrl l -m ctrl; sleep 0.5; wtype "ag"; shot a-urlbar 2; wtype -k Escape -k Escape
free -m; du -sm "$HOME/.local/share/agos-browser"
timeout 20 $b $site/plain.html; shot d-plain 4
check "светлый сайт открылся тёмным" is 07080d
check "стиль с чужого адреса тоже пересчитан" no is ffe9b0 900,220
timeout 20 $b $site/own.html; shot e-own 4
check "сайт со своей тёмной темой не перекрашен" is 102030
wtype -M alt -M shift -k d -m shift -m alt; shot f-normal 3
check "Alt+Shift+D возвращает обычный вид" is f0fff0
timeout 20 $b $site/plain.html; shot g-plain 4
check "и светлому сайту" is ffffff
wtype -M alt -M shift -k d -m shift -m alt; sleep 3
check "и снова тёмный без перезагрузки" is 07080d
timeout 30 $b https://ru.wikipedia.org/wiki/Алма-Ата; shot h-wikipedia 9
timeout 30 $b https://www.nur.kz/; shot i-news 9
timeout 20 $b $site/plain.html; sleep 3
wlrctl pointer move -41 0; sleep 0.5; wlrctl pointer click; shot j-popup 2
wlrctl pointer move -62 166; sleep 0.5; wlrctl pointer click; sleep 2; wtype -k Escape; sleep 1
check "кнопка возвращает обычный вид одному сайту" is ffffff
timeout 20 $b http://localhost:8000/plain.html; shot k-other 4
check "другой сайт остаётся тёмным" is 07080d
timeout 20 $b "$site/motion.html#usual"; sleep 4
check "на обычном компьютере движение не тронуто" grep -q 'GET /motion-usual-false-infinite ' /tmp/http.log
# Галочка «Меньше эффектов» под кнопкой тёмного вида.
wlrctl pointer move -5000 -5000; sleep 0.3; wlrctl pointer move 1210 68; sleep 0.5; wlrctl pointer click; sleep 2
wlrctl pointer move -125 260; sleep 0.5; wlrctl pointer click; shot n-less 2; wtype -k Escape; sleep 1
timeout 20 $b "$site/motion.html#calm"; sleep 4
check "галочка убирает движение на сайтах" grep -q 'GET /motion-calm-false-1 ' /tmp/http.log
wtype -M ctrl o -m ctrl; shot b-filechooser 4; wtype -k Escape; sleep 1
# Зависший браузер: окно мёртвое, адрес из другой программы ждёт. Firefox в таком случае просил перезагрузку.
main=$(pgrep -o firefox-esr); kill -STOP "$main"
$b $site/after > /dev/null 2>&1 &
sleep 70; shot l-revived
check "зависший браузер заменён новым" no kill -0 "$main" 2>/dev/null
check "адрес не потерян" grep -q 'GET /after ' /tmp/http.log
check "просьбы о перезагрузке нет" sh -c '[ "$(wlrctl toplevel list | grep -c "^agos-browser")" = 1 ]'
main=$(pgrep -o firefox-esr)
check "после зависания видеокарты у браузера нет" [ -z "$(ls -d "/proc/$main/root/dev/dri" "/proc/$main/root/dev/nvidiactl" "/proc/$main/root/run/agos/ld.path" 2>/dev/null)" ]
check "и переменной драйвера нет" no grep -q __GLX_VENDOR "/proc/$main/environ"
check "причина записана" grep -q 'не отвечает, завершаю' "$HOME/.local/state/agos/browser.log"
wtype -k Escape; pkill -o firefox-esr; sleep 3
check "адрес с клавиатуры открылся" grep -q 'GET /typed ' /tmp/http.log
check "браузер закрылся" no pgrep firefox-esr
$b $site/ >> /tmp/browser.log 2>&1 &
shot c-again 10
check "второй запуск сразу после закрытия" sh -c 'pkill -o firefox-esr; sleep 0.2; '"$b $site/soon"' > /dev/null 2>&1 & sleep 12; grep -q "GET /soon " /tmp/http.log'
$b $site/; sleep 4
check "выбор для сайта пережил перезапуск" is ffffff
echo "проверка дошла до конца"
grep -v '^\[' /tmp/browser.log | grep -v 'channel error' | cut -c1-400 | head -60
labwc --exit
S
cat > /tmp/drive-weak <<'S'
#!/bin/sh
exec > /out/weak.log 2>&1
shot() { sleep "${2:-2}"; grim "/out/shots/$1.png"; }
check() { what=$1; shift; if "$@"; then echo "хорошо: $what"; else echo "ПЛОХО: $what"; fi; }
no() { ! "$@"; }
b=/usr/bin/agos-browser
site=http://127.0.0.1:8000
windows() { wlrctl toplevel list | grep -c "^$1:"; }
wtype -s 100000 -k Shift_L &
$b > /tmp/weak-browser.log 2>&1 &
sleep 12
timeout 20 $b "$site/motion.html#weak"; sleep 4
check "слабому компьютеру движение выключено" grep -q 'GET /motion-weak-true-1 ' /tmp/http.log
main=$(pgrep -o firefox-esr)
check "и видеокарта не дана" [ -z "$(ls -d "/proc/$main/root/dev/dri" "/proc/$main/root/dev/nvidiactl" 2>/dev/null)" ]
id=$(agos-site add "$site/motion.html#site" "Мой сайт")
check "сайт заведён" [ "$id" = agos-site-127-0-0-1 ]
check "и виден в списке" sh -c 'agos-site list | grep -q "^agos-site-127-0-0-1.Мой сайт.http"'
$b --site 127-0-0-1 > /tmp/site.log 2>&1 &
shot m-site 14
check "у сайта своё окно" [ "$(windows $id)" = 1 ]
check "и открыт его адрес" grep -q 'GET /motion-site-true-1 ' /tmp/http.log
own=$(for p in $(pgrep firefox-esr); do tr '\0' ' ' < /proc/$p/cmdline | grep -q -- "--name $id " && echo $p; done | head -n 1)
check "сайту виден только его профиль" [ "$(ls -A "/proc/$own/root/home/agos/.local/share" | tr '\n' ' ')" = "agos-sites " ]
check "а браузеру чужой не виден" [ ! -e "/proc/$main/root/home/agos/.local/share/agos-sites" ]
check "открытый сайт не удалить" no agos-site remove $id
check "второй запуск выходит сам" timeout 20 $b --site 127-0-0-1
sleep 3
check "и второго окна не делает" [ "$(windows $id)" = 1 ]
pkill -f -- "--name $id "; sleep 4
check "сайт удаляется вместе со входом" agos-site remove $id
check "профиля не осталось" [ ! -e "$HOME/.local/share/agos-sites/127-0-0-1" ]
check "чужой адрес не принят" no agos-site add 'file:///etc/passwd'
pkill -o firefox-esr; sleep 3
echo "проверка слабого компьютера дошла до конца"
labwc --exit
S
cat > /tmp/drive-theme <<'S'
#!/bin/sh
exec > /out/theme.log 2>&1
shot() { sleep "${2:-2}"; grim "/out/shots/$1.png"; }
check() { what=$1; shift; if "$@"; then echo "хорошо: $what"; else echo "ПЛОХО: $what"; fi; }
b=/usr/bin/agos-browser
# Тему браузер берёт только при новом запуске: прежний должен закрыться весь.
close() { pkill firefox-esr; for _ in $(seq 20); do pgrep firefox-esr > /dev/null || break; sleep 0.5; done; pkill -9 firefox-esr; sleep 2; }
wtype -s 100000 -k Shift_L &
close
# Выбранная тема (ADR 0065): окно и собственные страницы. Обычные цвета сначала, чтобы было с чем сравнить.
# Доля точек экрана ровно такого цвета больше $2 процентов.
covers() { grim -t ppm - | python3 -c 'import sys
d = sys.stdin.buffer.read().split(b"\n", 3)[3]
c = bytes.fromhex(sys.argv[1])
n = sum(d[i:i + 3] == c for i in range(0, len(d), 3)) * 100 / (len(d) // 3)
print(f"цвет {sys.argv[1]}: {n:.1f}% экрана")
sys.exit(n <= float(sys.argv[2]))' "$1" "$2"; }
$b about:preferences >> /tmp/browser.log 2>&1 &
sleep 10; shot o-usual
check "без темы полоса обычная" covers 0e0f15 1
close
mkdir -p "$HOME/.config/agos/theme"
cp /repo/tests/data/look-ocean.css "$HOME/.config/agos/theme/browser.css"
{ echo '@-moz-document url-prefix("about:"), url-prefix("chrome:") {'; cat /repo/tests/data/look-ocean.css; echo '}'; } > "$HOME/.config/agos/theme/browser-pages.css"
$b about:preferences >> /tmp/browser.log 2>&1 &
# Повторный запуск после закрытия бывает долгим: ждём окно, а не считаем секунды.
for _ in $(seq 30); do sleep 3; covers 0f1b25 1 > /dev/null && break; done
shot p-ocean
tail -n 15 "$HOME/.local/state/agos/browser.log"; pgrep -a firefox-esr | head -3 | cut -c 1-200
check "полоса браузера взяла тему" covers 0f1b25 1
check "страницы браузера взяли тему" covers 06121c 20
rm -r "$HOME/.config/agos/theme"
close
echo "проверка темы дошла до конца"
labwc --exit
S
chmod +x /tmp/drive /tmp/drive-old /tmp/drive-weak /tmp/drive-theme; chmod 777 /out /out/shots
su agos -s /bin/sh -c 'timeout 40 sh /tmp/session old' || true
cp /tmp/new.ja $omni; cp /tmp/new.build /usr/share/agos/browser/build
su agos -s /bin/sh -c 'timeout 360 sh /tmp/session new' || true
# Старый компьютер (ADR 0045).
printf 'effects=less\ngpu=nvidia-old\n' > /run/agos/tier
su agos -s /bin/sh -c 'timeout 150 sh /tmp/session weak' || true
unlink /run/agos/tier
# Последней, чтобы не менять профиль остальным проверкам.
su agos -s /bin/sh -c 'timeout 200 sh /tmp/session theme' || true
cat /out/drive.log /out/weak.log /out/theme.log; tail -5 /tmp/labwc.log
grep -q "проверка слабого компьютера дошла до конца" /out/weak.log
grep -q "проверка дошла до конца" /out/drive.log
grep -q "проверка темы дошла до конца" /out/theme.log
# Строка с «!» роняет проверку, только когда она последняя.
! grep -q "ПЛОХО" /out/drive.log /out/weak.log /out/theme.log
