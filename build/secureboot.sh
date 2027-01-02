#!/bin/bash
# Подпись загрузчика и UKI своим ключом Secure Boot (ADR 0072). Запускает человек
# на своей машине: закрытый ключ не лежит ни в репозитории, ни на GitHub.
#
#   build/secureboot.sh image   <agos.img>          <db.key> <db.crt>
#   build/secureboot.sh package <build/out/update>  <db.key> <db.crt>
#
# image подписывает файлы на загрузочном разделе образа, до записи на флешку, и
# кладёт туда agos-db.cer для прошивки. package подписывает UKI пакета обновления
# и заново считает манифест: после этого его подписывают ключом обновлений.
# Нужны sbsigntool, mtools, openssl и python3.
set -euo pipefail

root=$(cd "$(dirname "$0")/.." && pwd)

die() {
	echo "secureboot: $*" >&2
	exit 1
}

[ $# = 4 ] || die "как запускать: build/secureboot.sh image|package <что> <db.key> <db.crt>"
mode=$1 target=$2 key=$3 crt=$4
for tool in sbsign sbverify openssl python3; do
	command -v "$tool" >/dev/null || die "нет программы $tool"
done
[ -f "$key" ] || die "нет ключа $key"
[ -f "$crt" ] || die "нет сертификата $crt"
case "$(realpath "$key")" in
"$(realpath "$root")"/*) die "закрытый ключ лежит внутри репозитория: перенесите его" ;;
esac

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

# sign <файл>: подписывает на месте и сразу проверяет.
sign() {
	sbsign --key "$key" --cert "$crt" --output "$1.signed" "$1" >/dev/null
	sbverify --cert "$crt" "$1.signed" >/dev/null || die "подпись не проверилась: ${1##*/}"
	mv "$1.signed" "$1"
}

case "$mode" in
image)
	command -v mcopy >/dev/null || die "нет программы mcopy (пакет mtools)"
	[ -f "$target" ] || die "нет образа $target"
	offset=$(python3 -B -c 'import pathlib, sys
sys.path.insert(0, sys.argv[1])
import bundle
print(bundle.slot_start(pathlib.Path(sys.argv[2]), "esp"))' "$root/build" "$target")
	files="EFI/BOOT/BOOTX64.EFI EFI/systemd/systemd-bootx64.efi \
		agos-a/agos.efi agos-a/safe.efi agos-b/agos.efi agos-b/safe.efi"
	# Сначала всё подписывается рядом, и только потом пишется в образ.
	for file in $files; do
		mkdir -p "$work/${file%/*}"
		mcopy -i "$target@@$offset" "::/$file" "$work/$file" || die "в образе нет $file"
		sign "$work/$file"
	done
	openssl x509 -in "$crt" -outform DER -out "$work/agos-db.cer"
	for file in $files agos-db.cer; do
		mcopy -o -i "$target@@$offset" "$work/$file" "::/$file" || die "не записался $file, образ брать заново"
	done
	echo "secureboot: образ подписан. Добавьте agos-db.cer с флешки в db прошивки, ключи Microsoft не удаляйте."
	;;
package)
	[ -f "$target/manifest" ] || die "нет пакета в $target, сначала make bundle"
	for name in agos-a agos-a-safe agos-b agos-b-safe; do
		cp "$target/$name.efi" "$work/$name.efi" || die "в пакете нет $name.efi"
		sign "$work/$name.efi"
	done
	for name in agos-a agos-a-safe agos-b agos-b-safe; do
		cp "$work/$name.efi" "$target/$name.efi"
	done
	python3 -B "$root/build/bundle.py" --manifest "$target"
	echo "secureboot: UKI пакета подписаны, манифест пересчитан. Теперь make sign."
	;;
*) die "незнакомое действие: $mode" ;;
esac
