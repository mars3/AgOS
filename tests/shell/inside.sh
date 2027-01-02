# Выполняется внутри контейнера Alpine, см. tests/shell_alpine.sh
export LANG=C.UTF-8
mount -t tmpfs tmpfs /run -o mode=755
# Устройства назвал udev самой машины, свой здесь не нужен.
ln -s /udev /run/udev
apk add -q bash python3 openrc seatd seatd-openrc hyprland linux-pam hyprland-plugins-hyprbars labwc jemalloc qt6-qtbase qt6-qtbase-x11 qt6-qtdeclarative qt6-qtsvg qt6-qtwayland \
	mesa-dri-gallium mesa-egl mesa-gbm mesa-gles xwayland xkeyboard-config icu-data-full font-liberation foot dbus doas doas-sudo-shim libxkbcommon \
	grim wayland-utils procps-ng wtype || exit 1
export ROOTFS=/ BUILT=/out/target/release
cp -a /quickshell/. /
quickshell --version || exit 1
bash /repo/build/screen.sh || exit 1
grep -q '^linux-lts' /etc/apk/world || echo linux-lts >> /etc/apk/world
NO_WINDOW=1 bash /repo/build/programs.sh || exit 1
sed -i '/^linux-lts/d' /etc/apk/world
install -m 0755 -t /usr/bin $BUILT/agos-programs $BUILT/agos-agents
install -D -m 0644 /repo/cloud/code/foot.ini /usr/share/agos/foot.ini
install -D -m 0644 -t /usr/share/applications /repo/cloud/desktop/agos-agents.desktop /repo/files/agos-files.desktop /repo/browser/agos-browser.desktop
printf 'NAME=AgOS\nVERSION=проверка\n' > /etc/agos-release
# Контейнер привилегированный: настоящие hwclock и ntpd перевели бы часы самой машины с проверкой.
for tool in /sbin/hwclock /usr/sbin/ntpd; do
	rm -f $tool
	printf '#!/bin/sh\necho "${0##*/} $*" >> /tmp/clock\n' > $tool
	chmod 755 $tool
done
fc-cache -f
chgrp video /dev/dri/* 2>/dev/null
ls -l /dev/dri /dev/uinput
timeout -k 5 500 python3 -u /repo/tests/shell/drive.py
