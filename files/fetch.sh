#!/bin/sh
# files/fetch.sh <папка>: исходники rustyfiles закреплённого коммита с заплатками AgOS.
# files/fetch.sh --id: номер этого набора исходников.
# git сверяет содержимое с номером коммита, поэтому подменить исходники по дороге нельзя.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
# shellcheck source=files/upstream
. "$here/upstream"
id=$(cat "$here/upstream" "$here/build" "$here"/patches/*.patch | sha256sum | cut -c1-16)
if [ "$1" = --id ]; then
	echo "$id"
	exit
fi
out=$1
[ "$(cat "$out/.agos" 2>/dev/null)" = "$id" ] && exit 0
rm -rf "$out"
git init -q "$out"
git -C "$out" fetch -q --depth 1 "$FILES_URL" "$FILES_COMMIT"
git -C "$out" -c advice.detachedHead=false checkout -q FETCH_HEAD
for patch in "$here"/patches/*.patch; do
	git -C "$out" apply "$patch"
done
echo "$id" > "$out/.agos"
