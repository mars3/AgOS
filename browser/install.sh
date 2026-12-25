#!/bin/sh
# Ставит браузер AgOS в корень $1 поверх пакета firefox-esr. $2 — рабочая папка
# со значками PNG, русским пакетом ru.xpi и собранным typing.c. Общая часть образа и проверки.
set -eu
root=${1%/}
work=$2
here=$(cd "$(dirname "$0")" && pwd)
app=$root/usr/lib/firefox-esr
share=$root/usr/share/agos/browser

cp "$here/icon.svg" "$work/icon.svg"
python3 "$here/../build/browser.py" "$root/" "$work/ru.xpi" "$work"

install -D -m 0755 "$here/agos-browser" "$root/usr/bin/agos-browser"
install -D -m 0755 "$here/../build/files/agos-a11y" "$root/usr/libexec/agos-a11y"
install -D -m 0755 "$work/typing.so" "$root/usr/lib/agos/browser-typing.so"
install -D -m 0644 "$here/agos-browser.desktop" "$root/usr/share/applications/agos-browser.desktop"
install -D -m 0644 "$here/icon.svg" "$root/usr/share/icons/hicolor/scalable/apps/agos-browser.svg"
install -D -m 0644 "$here/policies.json" "$app/distribution/policies.json"
install -m 0644 "$here/agos.js" "$app/browser/defaults/preferences/zz-agos.js"
install -D -m 0644 "$here/gtk-3.0/gtk.css" "$root/usr/share/themes/AgOS/gtk-3.0/gtk.css"

mkdir -p "$share/chrome" "$root/usr/share/agos/style"
cp -r "$here/../style/." "$root/usr/share/agos/style/"
cp -r "$here/config" "$share/"
printf '[Global]\nid=agos\nversion=1.0\nabout=На основе Mozilla Firefox ESR из Alpine Linux\n' > "$app/distribution/distribution.ini"
install -m 0644 "$here/chrome/userChrome.css" "$here/chrome/tokens.css" "$share/chrome/"
# @import внутри @-moz-document невозможен, а чужим сайтам наш стиль не нужен.
{
	echo '/* Собран browser/install.sh. Только для собственных страниц браузера. */'
	echo '@-moz-document url-prefix("about:"), url-prefix("chrome:") {'
	cat "$here/../style/agos.css" "$here/chrome/tokens.css" "$here/chrome/about.css"
	echo '}'
} > "$share/chrome/userContent.css"

# Имени и логотипа Firefox в системе не остаётся.
rm -f "$root/usr/bin/firefox-esr" "$root"/usr/share/applications/*firefox* "$root"/usr/share/metainfo/*firefox*
find "$root/usr/share/icons/hicolor" -name 'firefox*' -delete
