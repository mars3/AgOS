# Выполняется внутри контейнера Alpine, см. tests/browser_alpine.sh
apk add --no-cache -q firefox-esr icu-data-full font-liberation gtk+3.0-lang adwaita-icon-theme bubblewrap dbus \
	labwc mesa-dri-gallium mesa-egl mesa-gles grim wtype python3 gcc musl-dev rsvg-convert procps-ng wlrctl
mkdir -p /work /usr/share/fonts/inter
cp /repo/shell/fonts/*.ttf /usr/share/fonts/inter/; fc-cache
cp /out/ru.xpi /work/
gcc -shared -fPIC -O2 -Wall -Werror -o /work/typing.so /repo/browser/typing.c
for s in 16 22 24 32 48 64 128 192 256 384; do rsvg-convert -w $s -h $s /repo/browser/icon.svg -o /work/$s.png; done
/repo/browser/install.sh / /work
adduser -D -u 1000 agos
install -d -m 700 -o agos /run/user/1000
mkdir -p /www; cd /www
cat > index.html <<'H'
<!doctype html><meta charset=utf-8><title>Проверка браузера</title>
<h1>Здравствуй, мир</h1><p>Обычный сайт: Қазақша, русский, English. 😀</p>
<input placeholder="Поле сайта"> <button>Кнопка сайта</button> <input type=file>
H
echo "данные файла" > file.bin
python3 -m http.server -b 127.0.0.1 8000 > /tmp/http.log 2>&1 &
cat > /tmp/session <<'S'
export XDG_RUNTIME_DIR=/run/user/1000 HOME=/home/agos WLR_BACKENDS=headless WLR_RENDERER=pixman WLR_LIBINPUT_NO_DEVICES=1 XKB_DEFAULT_LAYOUT=us
cd; mkdir -p Документы; echo секрет > Документы/тайна.txt
# В системе программам нельзя нажимать клавиши и снимать экран. Проверке это нужно,
# поэтому из настроек убран только этот запрет.
cp -r /repo/build/files/labwc /tmp/labwc-conf
sed -i '/<privilegedInterfaces>/,/<\/privilegedInterfaces>/d' /tmp/labwc-conf/rc.xml
labwc -C /tmp/labwc-conf -s /tmp/drive > /tmp/labwc.log 2>&1
S
cat > /tmp/drive <<'S'
#!/bin/sh
exec > /out/drive.log 2>&1
shot() { sleep "${2:-2}"; grim "/out/shots/$1.png"; }
go() { wtype -M ctrl l -m ctrl; sleep 0.5; wtype "$1"; sleep 0.3; wtype -k Return; }
check() { what=$1; shift; if "$@"; then echo "хорошо: $what"; else echo "ПЛОХО: $what"; fi; }
no() { ! "$@"; }
b=/usr/bin/agos-browser
site=http://127.0.0.1:8000
# Клавиатура должна быть всё время, как у живого ПК: иначе первые нажатия теряются.
wtype -s 140000 -k Shift_L &
$b %u > /tmp/browser.log 2>&1 &
shot 1-newtab 12
check "окно называет себя agos-browser" sh -c 'wlrctl toplevel list | grep -q "^agos-browser: .*AgOS Web"'
check "второй запуск отдаёт адрес первому" timeout 20 $b $site/
shot 2-site 5
check "страница открылась" grep -q 'GET / ' /tmp/http.log
proc=/proc/$(pgrep -o firefox-esr); root=$proc/root
check "в домашней папке видны только загрузки" [ "$(ls -A "$root/home/agos" | tr '\n' ' ')" = ".config .local Загрузки " ]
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
wtype -M ctrl o -m ctrl; shot b-filechooser 4; wtype -k Escape; sleep 1
free -m; du -sm "$HOME/.local/share/agos-browser"
pkill -o firefox-esr; sleep 3
check "адрес с клавиатуры открылся" grep -q 'GET /typed ' /tmp/http.log
check "браузер закрылся" no pgrep firefox-esr
$b $site/ >> /tmp/browser.log 2>&1 &
shot c-again 10
echo "проверка дошла до конца"
grep -v '^\[' /tmp/browser.log | head -20
labwc --exit
S
chmod +x /tmp/drive; chmod 777 /out /out/shots; su agos -s /bin/sh -c 'timeout 150 sh /tmp/session' || true
cat /out/drive.log; tail -5 /tmp/labwc.log
grep -q "проверка дошла до конца" /out/drive.log
! grep -q "ПЛОХО" /out/drive.log
