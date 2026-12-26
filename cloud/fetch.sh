#!/bin/sh
# cloud/fetch.sh <папка>: исходники magpie закреплённого коммита. cloud/fetch.sh --id: номер этого набора.
# git сверяет содержимое с номером коммита, поэтому подменить исходники по дороге нельзя.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
# shellcheck source=cloud/upstream
. "$here/upstream"
id=$(cat "$here/upstream" "$here/build" | sha256sum | cut -c1-16)
if [ "$1" = --id ]; then
	echo "$id"
	exit
fi
out=$1
[ "$(cat "$out/.agos" 2>/dev/null)" = "$id" ] && exit 0
rm -rf "$out"
git init -q "$out"
git -C "$out" fetch -q --depth 1 "$MAGPIE_URL" "$MAGPIE_COMMIT"
git -C "$out" -c advice.detachedHead=false checkout -q FETCH_HEAD
echo "$id" > "$out/.agos"
