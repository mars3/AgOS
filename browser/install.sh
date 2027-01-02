#!/bin/sh
# Ставит браузер AgOS в корень $1 поверх пакета firefox-esr. $2 — рабочая папка
# со значками PNG, русским пакетом ru.xpi, движком darkreader.tgz и собранным typing.c.
# Общая часть образа и проверки.
set -eu
root=${1%/}
work=$2
here=$(cd "$(dirname "$0")" && pwd)
app=$root/usr/lib/firefox-esr
share=$root/usr/share/agos/browser

cp "$here/icon.svg" "$work/icon.svg"

# Тёмный вид сайтов: наше дополнение с движком Dark Reader (MIT). Движок ждёт
# chrome.runtime от страницы. В дополнении он настоящий, поэтому даём пустой.
dark=$work/agos-dark
rm -rf "$dark"
cp -r "$here/dark" "$dark"
cp "$here/../style/agos.css" "$dark/"
tar -xzf "$work/darkreader.tgz" -C "$dark" --strip-components=1 package/darkreader.js package/LICENSE
{ echo '(function (chrome) {'; cat "$dark/darkreader.js"; echo '}).call(globalThis, { runtime: {} });'; } > "$dark/engine.js"
rm "$dark/darkreader.js"
install -D -m 0644 "$dark/LICENSE" "$root/usr/share/licenses/darkreader/LICENSE"

python3 "$here/../build/browser.py" "$root/" "$work/ru.xpi" "$work" "$dark"

install -D -m 0755 "$here/agos-browser" "$root/usr/bin/agos-browser"
install -D -m 0755 "$here/agos-site" "$root/usr/bin/agos-site"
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
sha256sum "$app/browser/omni.ja" | cut -c1-16 > "$share/build"
printf '[Global]\nid=agos\nversion=1.0\nabout=На основе Mozilla Firefox ESR из Alpine Linux\n' > "$app/distribution/distribution.ini"
install -m 0644 "$here/chrome/userChrome.css" "$here/chrome/tokens.css" "$share/chrome/"
# @import внутри @-moz-document невозможен, а чужим сайтам наш стиль не нужен.
{
	echo '/* Собран browser/install.sh. Только для собственных страниц браузера. */'
	# Выбранная тема: @import стоит раньше правил, а перебивает их своим !important.
	echo '@import url("file:///run/agos/look-pages.css");'
	echo '@-moz-document url-prefix("about:"), url-prefix("chrome:") {'
	cat "$here/../style/agos.css" "$here/chrome/tokens.css" "$here/chrome/about.css"
	echo '}'
} > "$share/chrome/userContent.css"

# Имени и логотипа Firefox в системе не остаётся.
rm -f "$root/usr/bin/firefox-esr" "$root"/usr/share/applications/*firefox* "$root"/usr/share/metainfo/*firefox*
find "$root/usr/share/icons/hicolor" -name 'firefox*' -delete
