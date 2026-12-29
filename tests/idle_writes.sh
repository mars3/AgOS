#!/bin/sh
# Кто пишет на раздел данных, пока человек ничего не делает. Только печатает, предела не ставит.
# Запускает tests/speed_boot.py внутри виртуальной машины от root.
seconds=${1:-180}
snap() {
	for p in /proc/[0-9]*; do
		w=$(awk '/^write_bytes/ { print $2 }' "$p/io" 2>/dev/null)
		[ -z "$w" ] || echo "${p#/proc/} $w $(tr '\0' ' ' < "$p/cmdline" 2>/dev/null | cut -c1-70) [$(cat "$p/comm" 2>/dev/null)]"
	done
}
# Записано секторов на открытый раздел данных.
sectors() { awk '$3 ~ /^dm-/ { s += $10 } END { print s + 0 }' /proc/diskstats; }
sync
sleep 20
touch /tmp/idle-mark
snap > /tmp/idle-before
a=$(sectors)
sleep "$seconds"
sync
b=$(sectors)
snap > /tmp/idle-after
echo "IDLE всего $(((b - a) / 2)) КиБ за $seconds с"
awk 'NR == FNR { old[$1] = $2; next } $2 > old[$1] { d = int(($2 - old[$1]) / 1024); $1 = ""; $2 = ""; print "IDLE процесс", d, "КиБ:" $0 }' \
	/tmp/idle-before /tmp/idle-after | sort -k3 -rn | head -n 15
find /var /home -xdev -type f -newer /tmp/idle-mark 2>/dev/null | head -n 30 | sed 's/^/IDLE файл /'
