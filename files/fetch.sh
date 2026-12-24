#!/bin/sh
# Кладёт в папку $1 исходники rustyfiles закреплённого коммита и накладывает заплатки AgOS.
# git сверяет содержимое с номером коммита, поэтому подменить исходники по дороге нельзя.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
# shellcheck source=files/upstream
. "$here/upstream"
out=$1
want=$(cat "$here/upstream" "$here"/patches/*.patch 2>/dev/null | sha256sum)
[ "$(cat "$out/.agos" 2>/dev/null)" = "$want" ] && exit 0
rm -rf "$out"
git init -q "$out"
git -C "$out" fetch -q --depth 1 "$FILES_URL" "$FILES_COMMIT"
git -C "$out" -c advice.detachedHead=false checkout -q FETCH_HEAD
for patch in "$here"/patches/*.patch; do
	[ -e "$patch" ] || continue
	git -C "$out" apply "$patch"
done
echo "$want" > "$out/.agos"
