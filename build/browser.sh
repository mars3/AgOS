#!/bin/bash
# Браузер в образе (ADR 0019): пакет firefox-esr, наш вид, имя и границы доступа.
# Вызывается из build/image.sh, когда корень образа уже есть.
set -euo pipefail

AGOS_ROOT=$(cd "$(dirname "$0")/.." && pwd)
cd "$AGOS_ROOT"
# shellcheck source=build/common.sh
. build/common.sh

TOOL="$AGOS_ROOT/.build/alpine"
ROOTFS="$TOOL/work/rootfs"
WORK="$TOOL/work/browser"

echo "agos: браузер"
version=$(browser/fetch.sh .packages)
grep -q "^firefox-esr $version-" packages.lock || die "перевод для Firefox $version, а в packages.lock другая версия: поправьте browser/fetch.sh"
mkdir -p "$WORK"
cp .packages/ru.xpi .packages/darkreader.tgz browser/icon.svg browser/typing.c "$WORK/"
tool_sh "apk add --no-cache rsvg-convert gcc musl-dev" || true
tool_sh "gcc -shared -fPIC -O2 -Wall -o /work/browser/typing.so /work/browser/typing.c"
for size in 16 22 24 32 48 64 128 192 256 384; do
	tool_sh "rsvg-convert -w $size -h $size /work/browser/icon.svg -o /work/browser/$size.png"
done
browser/install.sh "$ROOTFS" "$WORK"

# Скрипты пакетов при сборке не запускаются (см. busybox в build/image.sh), а без
# этих списков окно выбора файла закрывает программу.
chroot "$ROOTFS" /usr/bin/glib-compile-schemas /usr/share/glib-2.0/schemas
chroot "$ROOTFS" /usr/bin/gdk-pixbuf-query-loaders --update-cache
chroot "$ROOTFS" /usr/bin/gtk-query-immodules-3.0 --update-cache
chroot "$ROOTFS" /usr/bin/update-mime-database /usr/share/mime
chroot "$ROOTFS" /usr/bin/fc-cache -s

# Переводы программ нужны на трёх языках.
find "$ROOTFS/usr/share/locale" -mindepth 1 -maxdepth 1 ! -name ru ! -name kk ! -name 'en*' -exec rm -rf {} +
du -sm "$ROOTFS/usr/lib/firefox-esr"
