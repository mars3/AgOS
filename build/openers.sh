#!/bin/bash
# Программы для «Файлов» (ADR 0024): видео и музыка, редактор текста.
# Вызывается из build/image.sh после browser.sh: оттуда шрифты, темы и списки GTK.
set -euo pipefail

AGOS_ROOT=$(cd "$(dirname "$0")/.." && pwd)
cd "$AGOS_ROOT"
# shellcheck source=build/common.sh
. build/common.sh
ROOTFS="$AGOS_ROOT/.build/alpine/work/rootfs"

echo "agos: видео, тексты"
apps/install.sh "$ROOTFS"
chroot "$ROOTFS" /usr/bin/glib-compile-schemas /usr/share/glib-2.0/schemas
chroot "$ROOTFS" /usr/bin/update-mime-database /usr/share/mime
for tool in mpv mousepad bwrap; do
	chroot "$ROOTFS" /usr/bin/which "$tool" >/dev/null || die "нет программы $tool"
done
