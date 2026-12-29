#!/bin/sh
# apps/genoffice/fetch.sh <папка>: исходники GenOffice закреплённого коммита с правками AgOS.
# apps/genoffice/fetch.sh --id: номер этого набора исходников.
# git сверяет содержимое с номером коммита, поэтому подменить исходники по дороге нельзя.
# Названия и цвета меняет brand.mjs уже при сборке: ему нужен Node.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
# shellcheck source=apps/genoffice/upstream
. "$here/upstream"
style=$here/../../style/agos.css
id=$({ cat "$here/upstream" "$here/build" "$here/pack" "$here/brand.mjs" "$style" "$here"/patches/*.patch
	find "$here/add" -type f | LC_ALL=C sort | xargs cat; } | sha256sum | cut -c1-16)
if [ "$1" = --id ]; then
	echo "$id"
	exit
fi
out=$1
[ "$(cat "$out/.agos/id" 2>/dev/null)" = "$id" ] && exit 0
rm -rf "$out"
git init -q "$out"
git -C "$out" fetch -q --depth 1 "$OFFICE_URL" "$OFFICE_COMMIT"
git -C "$out" -c advice.detachedHead=false checkout -q FETCH_HEAD
for patch in "$here"/patches/*.patch; do
	git -C "$out" apply "$patch"
done
cp -r "$here/add/." "$out/"
mkdir "$out/.agos"
cp "$here/build" "$here/pack" "$here/brand.mjs" "$style" "$out/.agos/"
echo "$id" > "$out/.agos/id"
