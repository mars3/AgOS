#!/bin/sh
# Файловый менеджер на экране без монитора: labwc, видеокарту заменяет процессор.
# tests/files_ui.sh <папка для снимков>. Нужны labwc, grim, wtype и lavapipe.
set -eu
out=$1
HOME=$(mktemp -d)
XDG_RUNTIME_DIR=$(mktemp -d)
export HOME XDG_RUNTIME_DIR WLR_BACKENDS=headless WLR_LIBINPUT_NO_DEVICES=1 WLR_RENDERER=pixman
unset DISPLAY WAYLAND_DISPLAY XDG_CONFIG_HOME XDG_DATA_HOME
log=$out/files.log
mkdir -p "$out" "$HOME/labwc"
echo '<labwc_config><core><decoration>server</decoration></core><windowRules><windowRule identifier="agos-files" serverDecoration="no"/></windowRules></labwc_config>' > "$HOME/labwc/rc.xml"
labwc -C "$HOME/labwc" > "$out/labwc.log" 2>&1 &
labwc=$!
trap 'kill $labwc 2>/dev/null || true' EXIT
fail() {
	echo "files-ui: $*" >&2
	grim "$out/fail.png" || true
	tail -n 40 "$log" "$out/labwc.log" >&2
	exit 1
}
# Ждёт, пока команда не удастся: until_ok <секунды> <что ждём> <команда>
until_ok() {
	n=$(($1 * 4))
	what=$2
	shift 2
	while ! "$@" > /dev/null 2>&1; do
		n=$((n - 1))
		[ $n -gt 0 ] || fail "не дождался: $what"
		sleep 0.25
	done
}
until_ok 20 "экран" sh -c 'ls "$XDG_RUNTIME_DIR"/wayland-?'
WAYLAND_DISPLAY=$(basename "$(ls -d "$XDG_RUNTIME_DIR"/wayland-? | head -n 1)")
export WAYLAND_DISPLAY

agos-files > "$log" 2>&1 &
app=$!
sleep 8
kill -0 $app || fail "программа закрылась"
grim "$out/home.png"
for dir in Документы Загрузки Изображения Музыка Видео; do
	[ -d "$HOME/$dir" ] || fail "нет папки $dir"
done

# Как человек: открыть папку, удалить файл, найти его в корзине и вернуть.
cd "$HOME/Документы"
mkdir -p Поездка
echo "Билеты, паспорт, зарядка" > "Список дел.txt"
echo "1;2;3" > Бюджет.csv
echo 'print("привет")' > скрипт.py
head -c 300000 /dev/zero > "Отчёт за декабрь.pdf"
grim -g "0,0 320x240" "Снимок экрана.png"
agos-files "$HOME/Документы" >> "$log" 2>&1
sleep 3
grim "$out/folder.png"
# Медленная машина может потерять нажатие, поэтому клавиши повторяются.
press_until() {
	what=$1
	keys=$2
	shift 2
	for _ in 1 2 3 4 5; do
		eval "$keys"
		sleep 1.5
		"$@" && return
	done
	fail "не дождался: $what"
}
press_until "файлы в корзине" "wtype -M ctrl a -m ctrl; sleep 0.5; wtype -k Delete" \
	test -f "$HOME/.local/share/Trash/files/Бюджет.csv"
[ -z "$(ls)" ] || fail "файлы остались на месте"
grim "$out/deleted.png"
press_until "файлы вернулись из корзины" "wtype -M ctrl z -m ctrl" test -f Бюджет.csv
[ "$(cat Бюджет.csv)" = "1;2;3" ] || fail "файл вернулся другим"
kill -0 $app || fail "программа закрылась"
# Архив открывается как папка, файл из него открывает программа из mimeapps.list.
# Пробел на песне запускает проигрыватель. Вместо программ здесь записки о том, что им передали.
mkdir -p "$HOME/.local/share/applications" "$HOME/Архив" "$HOME/Песня" "$HOME/внутри"
for name in editor player; do
	printf '#!/bin/sh\ncp "$1" "%s"\n' "$HOME/$name.got" > "$HOME/$name"
	chmod +x "$HOME/$name"
	printf '[Desktop Entry]\nType=Application\nName=%s\nExec=%s %%f\n' "$name" "$HOME/$name" > "$HOME/.local/share/applications/agos-$name.desktop"
done
echo "из архива" > "$HOME/внутри/текст.txt"
tar -C "$HOME/внутри" -czf "$HOME/Архив/архив.tar.gz" .
echo "звук" > "$HOME/Песня/песня.mp3"
agos-files "$HOME/Архив" >> "$log" 2>&1
sleep 2
wtype -M ctrl a -m ctrl; sleep 0.5; wtype -k Return
sleep 2
grim "$out/archive.png"
press_until "файл из архива открыт" "wtype -M ctrl a -m ctrl; sleep 0.5; wtype -k Return" cmp "$HOME/внутри/текст.txt" "$HOME/editor.got"
agos-files "$HOME/Песня" >> "$log" 2>&1
sleep 2
press_until "пробел запустил проигрыватель" "wtype -M ctrl a -m ctrl; sleep 0.5; wtype -k space" cmp "$HOME/Песня/песня.mp3" "$HOME/player.got"
# Одно окно на все запуски.
# (--directlook: окно быстрого просмотра, его держит наготове первая копия)
[ "$(pgrep -ax rustyfiles | grep -vc directlook)" = 1 ] || fail "открылась вторая копия программы"
echo "files-ui: хорошо. Открывается, удаляет в корзину и возвращает, заходит в архив, по пробелу играет"
