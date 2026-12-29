# Общее для image/init и службы agos-health: найти свой диск и счётчик попыток.
# Решения: docs/adr/0023-boot-counter.md

# Диск, на котором лежит раздел $1.
disk_of() {
	path=$(readlink -f "/sys/class/block/$1")
	path=${path%/*}
	echo "${path##*/}"
}

# Разделы с таким именем: на всех дисках или только на диске $2.
named() {
	for file in /sys/class/block/*/uevent; do
		grep -qx "PARTNAME=$1" "$file" 2>/dev/null || continue
		dev=${file%/uevent}
		dev=${dev##*/}
		[ -z "$2" ] || [ "$(disk_of "$dev")" = "$2" ] || continue
		echo "$dev"
	done
}

# Счётчик systemd-boot лежит в имени файла записи: agos-a+1.conf — попытка
# есть, agos-a+0-1.conf — потрачена. Для копии $2 на диске $1 ставит счётчик $3.
# С четвёртым аргументом меняет его, только если сейчас он равен $4.
set_tries() {
	umount /run/esp 2>/dev/null
	mkdir -p /run/esp
	mount -t vfat -o rw,noatime "/dev/$(named esp "$1")" /run/esp || return 1
	entries=/run/esp/loader/entries
	to=$entries/agos-$2$3.conf
	done=1
	if [ -z "$4" ] || [ -e "$entries/agos-$2$4.conf" ]; then
		for entry in "$entries/agos-$2.conf" "$entries/agos-$2+"*.conf; do
			[ -e "$entry" ] || continue
			[ "$entry" = "$to" ] || mv -f "$entry" "$to"
			done=0
		done
	fi
	sync
	umount /run/esp || return 1
	return $done
}
