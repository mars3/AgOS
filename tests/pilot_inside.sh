# Выполняется внутри контейнера Alpine, см. tests/pilot_alpine.sh
apk add --no-cache -q cargo pkgconf libxkbcommon-dev wayland-dev libxkbcommon wayland-libs-client gcc musl-dev \
	firefox-esr font-liberation mousepad bubblewrap dbus at-spi2-core labwc grim wtype mesa-dri-gallium mesa-egl mesa-gles \
	python3 util-linux procps-ng
mkdir -p /work && cp -r /repo/shell /repo/style /repo/agent /repo/control /repo/cloud /repo/voice /work/
cd /work/shell
CARGO_HOME=/out/cargo CARGO_TARGET_DIR=/out/target cargo build --release --locked --bin agos-pilot 2>&1 | tail -n 3
install -m 0755 /out/target/release/agos-pilot /usr/libexec/agos-pilot
install -D -m 0644 /repo/build/files/pilot/rc.xml /etc/agos/pilot/rc.xml
install -D -m 0755 /repo/build/files/agos-a11y /usr/libexec/agos-a11y
# Браузер без перевода и тёмного вида: проверяется стол, а не сам браузер (для него tests/browser_alpine.sh).
install -m 0755 /repo/browser/agos-browser /usr/bin/agos-browser
install -m 0755 /repo/apps/editor/agos-editor /usr/bin/agos-editor
install -m 0755 /repo/apps/player/agos-speaker /usr/bin/agos-speaker
install -m 0644 /repo/browser/agos.js /usr/lib/firefox-esr/browser/defaults/preferences/zz-agos.js
mkdir -p /usr/share/agos/browser/chrome
cp -r /repo/browser/chrome/. /usr/share/agos/browser/chrome/
cp -r /repo/browser/config /usr/share/agos/browser/
echo test > /usr/share/agos/browser/build
gcc -shared -fPIC -O2 -o /usr/lib/browser-typing.so /repo/browser/typing.c
install -D -m 0755 /usr/lib/browser-typing.so /usr/lib/agos/browser-typing.so
install -D -m 0644 -t /usr/share/applications /repo/browser/agos-browser.desktop /repo/apps/editor/agos-editor.desktop
adduser -D -u 1000 agos
addgroup -S agos-pilot
adduser -S -D -H -h /var/agos/pilot -s /sbin/nologin -G agos-pilot agos-pilot
echo тайна > /home/agos/тайна.txt
mkdir -p /run/agos /www
cp /repo/tests/pilot_form.html /www/index.html
(cd /www && exec python3 -m http.server -b 127.0.0.1 8000 > /tmp/http.log 2>&1) &
ok=0
SHOTS=/out/shots timeout -k 5 300 python3 -u /repo/tests/pilot_drive.py < /dev/null || ok=1
[ $ok = 0 ] || tail -n 30 /var/agos/pilot/.local/state/agos/browser.log 2>/dev/null || true
exit $ok
