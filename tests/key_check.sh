#!/bin/sh
# Проверка из image/init «у раздела данных ровно один ключ» на настоящем cryptsetup. Нужен только cryptsetup.
set -eu
cd "$(dirname "$0")/.."
dir=$(mktemp -d)
trap 'rm -rf "$dir"' EXIT
eval "$(sed -n '/^one_key() {/,/^}/p' image/init)"
# Быстрая функция ключа: проверяется счёт слотов, а не стойкость.
fast="--pbkdf pbkdf2 --pbkdf-force-iterations 1000"
truncate -s 32M "$dir/data"
printf first | cryptsetup luksFormat --batch-mode --type luks2 $fast --key-file - "$dir/data"
one_key "$dir/data" || { echo "ПЛОХО: новый раздел с одним паролем не принят"; exit 1; }
printf second > "$dir/second"
printf first | cryptsetup luksAddKey --batch-mode $fast --key-file - "$dir/data" "$dir/second"
! one_key "$dir/data" || { echo "ПЛОХО: второй ключ не замечен"; exit 1; }
echo "Ключ раздела данных: проверка в порядке"
