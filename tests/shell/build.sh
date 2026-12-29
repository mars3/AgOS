# Выполняется внутри контейнера Alpine, см. tests/shell_alpine.sh. Собирает экран и Quickshell порознь.
set -e
apk add -q cargo pkgconf libxkbcommon-dev wayland-dev
# Quickshell ставит свои пакеты сам, два apk одновременно мешают друг другу.
if [ ! -d "/packages/$READY" ]; then
	rm -rf /tmp/ready
	/out/quickshell/.agos/build /out/quickshell /tmp/ready > /out/quickshell.log 2>&1 || { grep -E -A3 '(error|Error|undefined)' /out/quickshell.log | grep -v deprecated | head -n 60; tail -n 5 /out/quickshell.log; exit 1; }
	cp -a /tmp/ready "/packages/$READY"
fi
mkdir -p /work && cp -r /repo/shell /repo/style /repo/agent /repo/control /repo/cloud /repo/voice /work/
cd /work/shell
CARGO_HOME=/out/cargo CARGO_TARGET_DIR=/out/target cargo build --release --locked 2>&1 | tail -n 5
test -x /out/target/release/agos-run
