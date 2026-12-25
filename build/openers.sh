#!/bin/bash
# Программы для «Файлов» (ADR 0024): видео и музыка, редактор текста, просмотр Office.
# Вызывается из build/image.sh после browser.sh: оттуда шрифты, темы и списки GTK.
set -euo pipefail

AGOS_ROOT=$(cd "$(dirname "$0")/.." && pwd)
cd "$AGOS_ROOT"
# shellcheck source=build/common.sh
. build/common.sh
ROOTFS="$AGOS_ROOT/.build/alpine/work/rootfs"

echo "agos: видео, тексты, Office"
apps/install.sh "$ROOTFS"
chroot "$ROOTFS" /usr/bin/glib-compile-schemas /usr/share/glib-2.0/schemas
chroot "$ROOTFS" /usr/bin/update-mime-database /usr/share/mime
for tool in mpv mousepad soffice bwrap; do
	chroot "$ROOTFS" /usr/bin/which "$tool" >/dev/null || die "нет программы $tool"
done
# Галереи, примеры, справка и мастера просмотру не нужны.
office=$(dirname "$(dirname "$(chroot "$ROOTFS" /bin/busybox readlink -f /usr/bin/soffice)")")
rm -rf "$ROOTFS$office/share/gallery" "$ROOTFS$office/share/template" "$ROOTFS$office/share/wizards" "$ROOTFS$office/help"
du -sm "$ROOTFS$office"
