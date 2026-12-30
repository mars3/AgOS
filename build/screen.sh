#!/bin/bash
# Экран в корне образа: программы, вид, шрифты, человек и группа экрана (ADR 0039).
# Вызывается из build/image.sh, когда экран и Quickshell собраны. tests/shell_inside.sh зовёт её для своего корня.
set -euo pipefail
cd "$(dirname "$0")/.."

TOOL=.build/alpine
ROOTFS=${ROOTFS:-$TOOL/work/rootfs}
BUILT=${BUILT:-$TOOL/shell/target/release}

install -D -m 0755 "$BUILT/agos-shell" "$ROOTFS/usr/bin/agos-shell"
install -D -m 0644 -t "$ROOTFS/usr/share/agos/shell" shell/qml/*.qml
install -D -m 0755 build/files/agos-session "$ROOTFS/usr/sbin/agos-session"
install -D -m 0755 -t "$ROOTFS/usr/libexec" build/files/agos-desktop build/files/agos-screen build/files/agos-lock build/files/agos-set-zone "$BUILT/agos-run"
install -D -m 0644 -t "$ROOTFS/etc/agos/hypr" build/files/hypr/*
install -D -m 0644 -t "$ROOTFS/etc/agos/labwc" build/files/labwc/*
install -D -m 0644 -t "$ROOTFS/etc/pam.d" build/files/pam/agos-lock
# Плитка «Настройки»: открыть их можно и просьбой к ИИ.
install -D -m 0644 -t "$ROOTFS/usr/share/applications" build/files/agos-settings.desktop
[ -f "$ROOTFS/usr/share/zoneinfo/Asia/Almaty" ] || { echo "agos: нет часовых поясов" >&2; exit 1; }
# Общий стиль: его читают экран, браузер и файловый менеджер.
install -D -m 0644 -t "$ROOTFS/usr/share/agos/style" style/agos.css
install -D -m 0644 -t "$ROOTFS/usr/share/agos/style/icons" style/icons/*.svg
# Без единого шрифта в системе labwc не запускается.
install -D -m 0644 -t "$ROOTFS/usr/share/fonts/exo2" shell/fonts/*.ttf
install -D -m 0644 build/files/fonts.conf "$ROOTFS/etc/fonts/local.conf"
install -D -m 0644 shell/fonts/Exo2-LICENSE.txt "$ROOTFS/usr/share/licenses/exo2/LICENSE.txt"

# Мышь, клавиатуру и видеовыход выдаёт seatd, и только группе экрана agos-desk. Самого человека в ней нет:
# иначе любая его программа читала бы и нажимала клавиши. Группа video нужна программам для рисования.
chroot "$ROOTFS" /usr/sbin/adduser -D -u 1000 agos
# Свой рабочий стол агента (ADR 0054): отдельный пользователь без групп, свой композитор labwc.
install -m 0755 -t "$ROOTFS/usr/libexec" "$BUILT/agos-pilot"
install -D -m 0644 -t "$ROOTFS/etc/agos/pilot" build/files/pilot/rc.xml
install -D -m 0755 build/files/pilot/agos-pilot "$ROOTFS/etc/init.d/agos-pilot"
chroot "$ROOTFS" /usr/sbin/addgroup -S agos-pilot
chroot "$ROOTFS" /usr/sbin/adduser -S -D -H -h /var/agos/pilot -s /sbin/nologin -G agos-pilot agos-pilot
chroot "$ROOTFS" /usr/sbin/addgroup agos video
chroot "$ROOTFS" /usr/sbin/addgroup -S agos-desk
grep -q 'command_args:-' "$ROOTFS/etc/init.d/seatd" || { echo "agos: seatd не возьмёт группу из conf.d" >&2; exit 1; }
echo 'command_args="-g agos-desk"' >> "$ROOTFS/etc/conf.d/seatd"
# Смена владельца снимает setgid, поэтому сначала группа.
chroot "$ROOTFS" /bin/chown root:agos /usr/libexec/agos-run
chroot "$ROOTFS" /bin/chmod 2755 /usr/libexec/agos-run
