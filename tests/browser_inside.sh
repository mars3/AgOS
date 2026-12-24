# Выполняется внутри контейнера Alpine, см. tests/browser_alpine.sh
apk add --no-cache -q firefox-esr icu-data-full font-liberation gtk+3.0-lang adwaita-icon-theme bubblewrap dbus \
	labwc mesa-dri-gallium mesa-egl mesa-gles grim wtype python3 rsvg-convert procps-ng wlrctl
python3 /repo/tests/look.py
mkdir -p /work /usr/share/agos /usr/share/fonts/inter
cp /repo/shell/fonts/*.ttf /usr/share/fonts/inter/; fc-cache
cp -r /repo/style /usr/share/agos/style
cp /out/ru.xpi /work/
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
labwc -C /repo/build/files/labwc -s /tmp/drive > /tmp/labwc.log 2>&1
S
cat > /tmp/drive <<'S'
#!/bin/sh
exec > /out/drive.log 2>&1
shot() { sleep "${2:-2}"; grim "/out/shots/$1.png"; echo "снимок $1"; }
go() { wtype -M ctrl l -m ctrl; sleep 0.5; wtype "$1"; sleep 0.3; wtype -k Return; }
b=/usr/bin/agos-browser
$b > /tmp/browser.log 2>&1 &
shot 1-newtab 12
cat /tmp/browser.log; timeout 20 $b http://127.0.0.1:8000/ > /tmp/second.log 2>&1; echo "второй запуск: $?"
shot 2-site 5
ps -o pid,user,rss,oom,args 2>/dev/null || ps aux
pid=$(pgrep -o firefox-esr); echo "дом браузера:"; ls -A "/proc/$pid/root/home/agos" "/proc/$pid/root/run/user/1000" "/proc/$pid/root/run"
grep -E 'Uid|CapEff' "/proc/$pid/status"; grep -h '^Seccomp:' $(pgrep -f isForBrowser | sed 's|.*|/proc/&/status|') | sort | uniq -c
timeout 20 $b http://127.0.0.1:8000/file.bin; shot 3-download 4; cat /tmp/http.log; ls -la "$HOME/Загрузки"
go about:preferences; shot 4-preferences 5
go about:policies#errors; shot 5-policies 3; wtype -k Tab -k Tab -k End; shot 5-policies 1
go about:support; shot 6-support 4
go file:///home/agos/; shot 7-home 3
timeout 20 $b "file://$HOME/Документы/%D1%82%D0%B0%D0%B9%D0%BD%D0%B0.txt"; echo "файл: $?"; shot 7-file 3
go chrome://browser/content/aboutDialog.xhtml; shot 8-about 3
go http://127.0.0.1:1/; shot 9-error 3
wtype -M shift -k F10 -m shift; shot b-context 2; wtype -k Escape
wlrctl pointer move -5000 -5000; wlrctl pointer move 1248 68; wlrctl pointer click; shot c-menu 2; wtype -k Escape; timeout 20 $b http://127.0.0.1:8000/; shot e-site 3
go "как"; wtype -M ctrl l -m ctrl; sleep 0.5; wtype "про"; shot d-urlbar 2; wtype -k Escape -k Escape
wtype -M ctrl o -m ctrl; shot a-filechooser 4; wtype -k Escape; sleep 1
wlrctl toplevel list
grep -v '^\[' /tmp/browser.log | head -40; cat /tmp/second.log | head
free -m; du -sm "$HOME/.local/share/agos-browser"
labwc --exit
S
chmod +x /tmp/drive; chmod 777 /out /out/shots; su agos -s /bin/sh -c 'timeout 110 sh /tmp/session' || true
cat /out/drive.log; tail -5 /tmp/labwc.log; ls -la /out/shots
