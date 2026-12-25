#!/bin/sh
# apps/install.sh <корень системы>: программы, которыми «Файлы» открывают видео, музыку, тексты и Office (ADR 0024).
# Сами mpv, Mousepad и LibreOffice ставятся пакетами Alpine.
set -eu
cd "$(dirname "$0")/.."
root=${1%/}
apps=$root/usr/share/applications
share=$root/usr/share/agos

install -D -m 0755 -t "$root/usr/bin" apps/player/agos-player apps/player/agos-speaker apps/editor/agos-editor apps/office/agos-office
install -D -m 0644 -t "$apps" apps/player/agos-player.desktop apps/editor/agos-editor.desktop apps/office/agos-office.desktop

install -D -m 0755 apps/player/agos-sound "$root/etc/init.d/agos-sound"
install -D -m 0644 -t "$share/player" apps/player/mpv.conf apps/player/input.conf
install -D -m 0644 apps/player/agos.lua "$share/player/scripts/agos.lua"

install -D -m 0644 browser/gtk-3.0/gtk.css "$root/usr/share/themes/AgOS/gtk-3.0/gtk.css"
install -D -m 0644 apps/editor/20_agos.gschema.override "$root/usr/share/glib-2.0/schemas/20_agos.gschema.override"
colors=$(sed -n 's/^ *--agos-\([a-z-]*\): *\(#[0-9a-f]*\);.*/s|@\1@|\2|g/p' style/agos.css)
mkdir -p "$root/usr/share/gtksourceview-4/styles"
sed "$colors" apps/editor/agos.xml.in > "$root/usr/share/gtksourceview-4/styles/agos.xml"
! grep -n '@' "$root/usr/share/gtksourceview-4/styles/agos.xml" || { echo "в agos.css нет этих цветов" >&2; exit 1; }

# Свои ярлыки программ не нужны: экран и «Файлы» открывают их через наши.
rm -f "$apps/mpv.desktop" "$apps"/org.xfce.mousepad*.desktop "$apps"/libreoffice*.desktop "$apps"/startcenter.desktop "$apps"/base.desktop "$apps"/calc.desktop "$apps"/draw.desktop "$apps"/impress.desktop "$apps"/math.desktop "$apps"/writer.desktop "$apps"/xsltfilter.desktop
