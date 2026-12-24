#!/bin/bash
# Скачивает веса модели из agent/model.json в указанную папку, сверяет sha256 и печатает путь.
set -euo pipefail
dir=$1
manifest="$(dirname "$0")/../agent/model.json"
field() { python3 -c 'import json, sys; print(json.load(open(sys.argv[1]))[sys.argv[2]])' "$manifest" "$1"; }
file=$(field file)
sum=$(field sha256)
mkdir -p "$dir"
if ! echo "$sum  $dir/$file" | sha256sum -c --quiet >/dev/null 2>&1; then
	curl -fL --retry 3 -o "$dir/$file.partial" "$(field source)"
	echo "$sum  $dir/$file.partial" | sha256sum -c >&2
	mv "$dir/$file.partial" "$dir/$file"
fi
echo "$dir/$file"
