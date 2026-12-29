#!/bin/sh
# Кладёт в папку $1 русский перевод от Mozilla для той же версии, что и пакет (ru.xpi),
# и движок тёмного вида сайтов Dark Reader (darkreader.tgz). Печатает версию Firefox.
set -eu
VERSION=153.9.0
LANG_SHA=da582abdbe1a53c6a9470206e9414b835684c248fd508701fba73e0fd154c6ac
DARK=4.9.135
DARK_SHA=e1448dbb485a7d7f7ce879cb71240c70f195e2c25349b0e8abc1a4108f4ec8e5
mkdir -p "$1"

# адрес, sha256, имя с версией, имя для сборки
get() {
	if ! echo "$2  $3" | sha256sum -c >/dev/null 2>&1; then
		curl -fL --retry 3 -o "$3.partial" "$1"
		echo "$2  $3.partial" | sha256sum -c >&2
		mv "$3.partial" "$3"
	fi
	cp "$3" "$4"
}
get "https://archive.mozilla.org/pub/firefox/releases/${VERSION}esr/linux-x86_64/xpi/ru.xpi" "$LANG_SHA" "$1/ru-$VERSION.xpi" "$1/ru.xpi"
get "https://registry.npmjs.org/darkreader/-/darkreader-$DARK.tgz" "$DARK_SHA" "$1/darkreader-$DARK.tgz" "$1/darkreader.tgz"
echo "$VERSION"
