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
git init -q "$out"
git -C "$out" fetch -q --depth 1 "$QUICKSHELL_URL" "$QUICKSHELL_COMMIT"
git -C "$out" -c advice.detachedHead=false checkout -q FETCH_HEAD
mkdir "$out/.agos"
cp "$here/build" "$out/.agos/"
echo "$id" > "$out/.agos/id"
