#!/bin/sh
# apps/genoffice/electron.sh <хранилище> <куда>: Electron с его библиотеками строго по electron.lock.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
store=$1
out=$2
edge=https://dl-cdn.alpinelinux.org/alpine/edge
mkdir -p "$store" "$out"
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
grep -v '^#' "$here/electron.lock" | while read -r name version sha; do
	file=$store/$name-$version.apk
	if ! echo "$sha  $file" | sha256sum -c > /dev/null 2>&1; then
		for part in community testing main; do
			curl -fsL --retry 3 -o "$file.partial" "$edge/$part/x86_64/$name-$version.apk" && break
		done
		echo "$sha  $file.partial" | sha256sum -c > /dev/null 2>&1 || {
			echo "agos: нет $name-$version с нужным sha256. Старые версии лежат в артефакте agos-packages, положите их в $store" >&2
			exit 1
		}
		mv "$file.partial" "$file"
	fi
	# Файл apk это несколько архивов подряд, tar читает их как один.
	tar -xzf "$file" -C "$tmp" 2> /dev/null || true
done
mv "$tmp/usr/lib/electron" "$out/electron"
# Метка внутри Electron ищет библиотеки рядом с ним. Остальная система их не видит.
find "$tmp/usr/lib" -maxdepth 1 -name '*.so*' -exec mv {} "$out/electron/" \;
rm -rf "$out/electron/resources" "$out/electron/chrome-sandbox"
find "$out/electron/locales" -name '*.pak' ! -name 'ru.pak' ! -name 'en-US.pak' -delete
[ -s "$out/electron/electron" ] && [ -s "$out/electron/locales/ru.pak" ]
