#!/bin/bash
# Экран AgOS на той же Alpine, что и в образе: настоящий Hyprland на виртуальной видеокарте, клавиши и мышь
# через uinput, границы программ, запасной labwc (ADR 0039). Нужны Docker, root и модуль ядра vkms.
# Снимки остаются в .build/shell-check/shots.
set -euo pipefail
cd "$(dirname "$0")/.."
out=$PWD/.build/shell-check
mkdir -p "$out/shots" "$out/cargo" "$out/target" .packages
ready=quickshell-$(apps/quickshell/fetch.sh --id)
# --build только собирает, --run только проверяет собранное.
if [ "${1:-}" != --run ]; then
	apps/quickshell/fetch.sh "$out/quickshell"
	docker run --rm -v "$PWD:/repo:ro" -v "$out:/out" -v "$PWD/.packages:/packages" -e "READY=$ready" alpine:3.25.1 sh /repo/tests/shell/build.sh
fi
[ "${1:-}" != --build ] || exit 0
sudo -n modprobe -a vkms uinput
docker run --rm --privileged --network host -v /dev:/dev -v /run/udev:/udev:ro -v "$PWD:/repo:ro" -v "$out:/out" -v "$PWD/.packages/$ready:/quickshell:ro" alpine:3.25.1 sh /repo/tests/shell/inside.sh
