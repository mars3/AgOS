# Выполняется внутри контейнера Alpine, см. tests/openers_alpine.sh
apk add --no-cache -q $(grep -E '^(firefox-esr|icu-data-full|font-|gtk\+|adwaita|bubblewrap|mpv|mousepad|libreoffice|shared-mime)' /repo/build/world) \
	dbus labwc mesa-dri-gallium mesa-egl mesa-gles grim wtype wlrctl python3 rsvg-convert procps-ng ffmpeg
mkdir -p /work /usr/share/fonts/inter
cp /repo/shell/fonts/*.ttf /usr/share/fonts/inter/; fc-cache
cp /out/ru.xpi /work/
for s in 16 22 24 32 48 64 128 192 256 384; do rsvg-convert -w $s -h $s /repo/browser/icon.svg -o /work/$s.png; done
/repo/browser/install.sh / /work
/repo/apps/install.sh /
glib-compile-schemas --strict /usr/share/glib-2.0/schemas
python3 /repo/tests/test_openers.py /usr/share/mime/globs2
adduser -D -u 1000 agos
install -d -m 700 -o agos /run/user/1000
mkdir /tmp/made; cd /tmp/made
ffmpeg -v error -f lavfi -i testsrc2=s=1280x720:r=25 -f lavfi -i sine=440 -t 60 -metadata title="Поездка в Алматы" -c:v libx264 -preset ultrafast -c:a aac clip.mp4
ffmpeg -v error -f lavfi -i sine=440 -t 60 -metadata title="Песня" -metadata artist="Исполнитель" song.mp3
printf 'Статья;Сумма\nБилеты;45000\n<b>Гостиница</b>;90000\n' > b.csv
cat > d.html <<'H'
<meta charset=utf-8><h1>Договор аренды</h1><p style="font-family:Calibri">Обычный текст: қазақша, русский, English.</p><table border=1><tr><td>Срок<td>12 месяцев</table>
H
cat > s.fodp <<'H'
<?xml version="1.0" encoding="UTF-8"?>
<office:document xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0" xmlns:draw="urn:oasis:names:tc:opendocument:xmlns:drawing:1.0" xmlns:text="urn:oasis:names:tc:opendocument:xmlns:text:1.0" xmlns:svg="urn:oasis:names:tc:opendocument:xmlns:svg-compatible:1.0" office:version="1.3" office:mimetype="application/vnd.oasis.opendocument.presentation"><office:body><office:presentation><draw:page draw:name="1"><draw:frame svg:x="2cm" svg:y="2cm" svg:width="20cm" svg:height="4cm"><draw:text-box><text:p>План на январь</text:p></draw:text-box></draw:frame></draw:page></office:presentation></office:body></office:document>
H
make() { soffice -env:UserInstallation=file:///tmp/lo --headless "$@" > /tmp/make.log 2>&1; }
make --convert-to 'docx:MS Word 2007 XML' --infilter='HTML (StarWriter)' d.html
make --convert-to xlsx --infilter='CSV:59,34,76' b.csv
make --convert-to pptx s.fodp
ls -l; cat /tmp/make.log
cat > /tmp/session <<'S'
export XDG_RUNTIME_DIR=/run/user/1000 HOME=/home/agos WLR_BACKENDS=headless WLR_RENDERER=pixman WLR_LIBINPUT_NO_DEVICES=1 XKB_DEFAULT_LAYOUT=us
cd; mkdir -p Документы Видео Музыка
cp /tmp/made/clip.mp4 Видео/Поездка.mp4; cp /tmp/made/clip.mp4 Видео/Поездка2.mp4; cp /tmp/made/song.mp3 Музыка/Песня.mp3
cp /tmp/made/d.docx Документы/Договор.docx; cp /tmp/made/b.xlsx Документы/Бюджет.xlsx; cp /tmp/made/s.pptx Документы/План.pptx
echo мусор > Видео/Сломан.mkv; head -c 3000 Документы/Бюджет.xlsx > Документы/Обрезан.xlsx
printf 'Список дел\n' > Документы/заметка.txt
# Нажимать клавиши и снимать экран разрешаем только здесь, как в tests/browser_inside.sh.
cp -r /repo/build/files/labwc /tmp/labwc-conf
sed -i '/<privilegedInterfaces>/,/<\/privilegedInterfaces>/d' /tmp/labwc-conf/rc.xml
labwc -C /tmp/labwc-conf -s /tmp/drive > /tmp/labwc.log 2>&1
S
cat > /tmp/drive <<'S'
#!/bin/sh
exec > /out/drive.log 2>&1
shot() { sleep "${2:-2}"; grim "/out/shots/$1.png"; }
check() { what=$1; shift; if "$@"; then echo "хорошо: $what"; else echo "ПЛОХО: $what"; fi; }
no() { ! "$@"; }
wtype -s 200000 -k Shift_L &
docs=$HOME/Документы

agos-player "$HOME/Видео/Поездка.mp4" > /tmp/player.log 2>&1 &
sleep 5
check "окно проигрывателя" sh -c 'wlrctl toplevel list | grep "^agos-player: Поездка в Алматы"'
p=$(pgrep -x mpv)
check "проигрыватель видит только папку файла" [ "$(ls -A "/proc/$p/root$HOME" | tr '\n' ' ')" = ".local Видео " ]
check "папка только для чтения" no touch "/proc/$p/root$HOME/Видео/x" 2>/dev/null
check "сети у него нет" no grep -q ' 0A' "/proc/$p/net/tcp"
check "сетевых карт у него нет" [ "$(grep -c : "/proc/$p/net/dev")" = 1 ]
wtype -k space; shot 1-video 1
agos-player "$HOME/Музыка/Песня.mp3" > /tmp/player2.log 2>&1 &
shot 2-music 4
check "проигрыватель один" [ "$(pgrep -xc mpv)" = 1 ]
check "место в видео запомнено" sh -c 'grep -hq "^start=" "$HOME"/.local/state/agos-player/*'
agos-player "$HOME/Видео/Сломан.mkv" > /tmp/player3.log 2>&1 &
shot 3-broken 3
pkill -x mpv
cat /tmp/player.log | tr '\r' '\n' | grep -v '^A' | head -30
check "все настройки mpv понятны" no grep -q 'rror parsing\|failed\. *$\|not found' /tmp/player.log

agos-editor "$docs/заметка.txt" > /tmp/editor.log 2>&1 &
sleep 4
agos-editor "$HOME/Видео/Сломан.mkv" >> /tmp/editor.log 2>&1
sleep 2
check "второй файл во вкладке того же окна" [ "$(wlrctl toplevel list | grep -c '^agos-editor: ')" = 1 ]
agos-editor "$docs/заметка.txt" >> /tmp/editor.log 2>&1
sleep 1
wtype -M ctrl -k End -m ctrl; sleep 0.5; wtype "Купить билеты"; sleep 0.5; wtype -M ctrl s -m ctrl
shot 4-editor 2
check "текст сохранён" grep -q "Купить билеты" "$docs/заметка.txt"
wtype -M ctrl f -m ctrl; shot 5-search 1; wtype -k Escape
wtype -M alt -k f -m alt; shot 6-menu 1; wtype -k Escape -k Escape
cat /tmp/editor.log
pkill -x mousepad

agos-browser > /tmp/browser.log 2>&1 &
sleep 10
for pair in "Договор.docx pdf" "Бюджет.xlsx html" "План.pptx pdf"; do
	set -- $pair
	timeout 60 agos-office "$docs/$1" > /tmp/office.log 2>&1
	check "$1 готов" [ -s "$(ls "$HOME/.local/share/agos-browser/open/"*/file/"${1%.*}.$2" 2>/dev/null)" ]
	shot "7-${1##*.}" 6
	wlrctl toplevel list | grep browser
	cat "$XDG_RUNTIME_DIR/agos-office.log"
done
timeout 60 agos-office "$docs/Обрезан.xlsx"
shot 8-broken 5
check "о сломанном файле сказано" sh -c 'grep -lq "Не получилось открыть" "$HOME"/.local/share/agos-browser/open/*/Документ.html'
check "документ человека не изменился" cmp /tmp/made/d.docx "$docs/Договор.docx"
check "копии для LibreOffice убраны" [ -z "$(find "$XDG_RUNTIME_DIR" -name 'agos-office.??????')" ]
pkill -o firefox-esr; sleep 2
echo "проверка дошла до конца"
labwc --exit
S
chmod +x /tmp/drive; chmod 777 /out /out/shots; su agos -s /bin/sh -c 'timeout 200 sh /tmp/session' || true
cat /out/drive.log; tail -5 /tmp/labwc.log
du -sm /usr/lib/libreoffice
grep -q "проверка дошла до конца" /out/drive.log
! grep -q "ПЛОХО" /out/drive.log
