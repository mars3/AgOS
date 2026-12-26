#!/bin/sh
# apps/quickshell/fetch.sh <папка>: исходники Quickshell закреплённого коммита.
# apps/quickshell/fetch.sh --id: номер этого набора исходников.
# git сверяет содержимое с номером коммита, поэтому подменить исходники по дороге нельзя.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
# shellcheck source=apps/quickshell/upstream
. "$here/upstream"
id=$(cat "$here/upstream" "$here/build" | sha256sum | cut -c1-16)
if [ "$1" = --id ]; then
	echo "$id"
	exit
fi
out=$1
[ "$(cat "$out/.agos/id" 2>/dev/null)" = "$id" ] && exit 0
rm -rf "$out"
take() {
	git init -q "$1"
	git -C "$1" fetch -q --depth 1 "$2" "$3"
	git -C "$1" -c advice.detachedHead=false checkout -q FETCH_HEAD
}
take "$out" "$QUICKSHELL_URL" "$QUICKSHELL_COMMIT"
mkdir "$out/.agos"
take "$out/.agos/cli11" "$CLI11_URL" "$CLI11_COMMIT"
cp "$here/build" "$out/.agos/"
echo "$id" > "$out/.agos/id"
