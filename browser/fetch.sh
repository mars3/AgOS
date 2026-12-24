#!/bin/sh
# Русский перевод от Mozilla для той же версии, что и пакет. Кладёт ru.xpi в папку $1.
set -eu
VERSION=153.9.0
SHA=da582abdbe1a53c6a9470206e9414b835684c248fd508701fba73e0fd154c6ac
file=$1/ru-$VERSION.xpi
mkdir -p "$1"
if ! echo "$SHA  $file" | sha256sum -c >/dev/null 2>&1; then
	curl -fL --retry 3 -o "$file.partial" "https://archive.mozilla.org/pub/firefox/releases/${VERSION}esr/linux-x86_64/xpi/ru.xpi"
	echo "$SHA  $file.partial" | sha256sum -c >&2
	mv "$file.partial" "$file"
fi
cp "$file" "$1/ru.xpi"
echo "$VERSION"
