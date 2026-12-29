#!/bin/sh
# Режим фокуса: кого замораживает, кого нет, и что всё оживает.
# Без root проверяет на подставном /proc. Под root с cgroup v2 ещё и на настоящих процессах.
set -eu
here=$(cd "$(dirname "$0")/.." && pwd)
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
fail() {
	echo "режим фокуса: $1" >&2
	exit 1
}

# pid ppid uid программа
make() {
	mkdir -p "$tmp/proc/$1"
	printf 'PPid:\t%s\nUid:\t%s\t%s\t%s\t%s\n' "$2" "$3" "$3" "$3" "$3" > "$tmp/proc/$1/status"
	ln -sf "$4" "$tmp/proc/$1/exe"
	echo '0::/' > "$tmp/proc/$1/cgroup"
}
make 10 1 1000 /usr/lib/firefox-esr/firefox-esr
make 11 10 1000 /usr/lib/firefox-esr/firefox-esr
make 12 10 1000 /usr/bin/helper
make 13 12 1000 /usr/bin/helper2
make 20 1 1000 /usr/bin/mpv
make 30 1 1000 /usr/bin/agos-shell
make 40 1 0 /usr/bin/mpv
mkdir -p "$tmp/cg"
: > "$tmp/cg/cgroup.procs"

export AGOS_FOCUS_APPS="$here/focus/focus-apps" AGOS_FOCUS_STATE="$tmp/focus" AGOS_FOCUS_FRONT="$tmp/front"
focus() {
	AGOS_FOCUS_PROC="$tmp/proc" AGOS_FOCUS_CG="$tmp/cg" "$here/focus/agos-focus" "$@"
}
frozen() {
	[ -f "$tmp/focus" ] && cut -d' ' -f1 "$tmp/focus" | sort -n | tr '\n' ' '
}

focus on > /dev/null
[ "$(frozen)" = '10 11 12 13 20 ' ] || fail "заморожено не то: $(frozen)"
grep -qx '13 / agos-browser' "$tmp/focus" || fail 'помощник не записан за своей программой'
[ "$(cat "$tmp/cg/agos-focus/cgroup.freeze")" = 1 ] || fail 'заморозка не включена'

# Перешёл к окну браузера: оживает только он.
echo agos-browser > "$tmp/front"
i=0
while [ "$(frozen)" != '20 ' ]; do
	i=$((i + 1))
	[ $i -lt 10 ] || fail "браузер не ожил: $(frozen)"
	sleep 1
done
rm "$tmp/front"
[ "$(cat "$tmp/cg/agos-focus/cgroup.freeze")" = 1 ] || fail 'остальные должны спать'

focus off > /dev/null
[ ! -e "$tmp/focus" ] || fail 'после off что-то осталось'
[ "$(cat "$tmp/cg/agos-focus/cgroup.freeze")" = 0 ] || fail 'заморозка не снята'

# Программа перед человеком не трогается.
focus on agos-player > /dev/null
[ "$(frozen)" = '10 11 12 13 ' ] || fail "тронута программа перед человеком: $(frozen)"
focus off > /dev/null

# Забытая тишина кончается сама.
AGOS_FOCUS_LIMIT=1 focus on > /dev/null
sleep 3
[ ! -e "$tmp/focus" ] || fail 'срок прошёл, а программы спят'
echo 'Режим фокуса проверен на подставном /proc'

# Настоящая заморозка ядром.
tree=/sys/fs/cgroup
[ -e $tree/cgroup.controllers ] || tree=/sys/fs/cgroup/unified
if [ "$(id -u)" != 0 ] || [ ! -e $tree/cgroup.controllers ]; then
	echo 'Настоящая заморозка не проверена: нужны root и cgroup v2'
	exit 0
fi
# Имя копии остаётся sleep: busybox узнаёт, кем быть, по имени.
mkdir "$tmp/bin"
cp "$(readlink -f "$(command -v sleep)")" "$tmp/bin/sleep"
echo "agos-player $tmp/bin/sleep" > "$tmp/apps"
"$tmp/bin/sleep" 60 &
victim=$!
real() {
	AGOS_FOCUS_APPS="$tmp/apps" AGOS_FOCUS_UID=0 AGOS_FOCUS_CG=$tree "$here/focus/agos-focus" "$@"
}
state() {
	sed -n 's/^frozen //p' $tree/agos-focus/cgroup.events
}
real on > /dev/null
i=0
while [ "$(state)" != 1 ]; do
	i=$((i + 1))
	[ $i -lt 10 ] || fail 'ядро не заморозило'
	sleep 1
done
grep -qx "$victim" $tree/agos-focus/cgroup.procs || fail 'процесс не в замороженной группе'
real off > /dev/null
[ "$(state)" = 0 ] || fail 'ядро не разморозило'
! grep -qx "$victim" $tree/agos-focus/cgroup.procs || fail 'процесс не вернулся'
kill "$victim"
rmdir $tree/agos-focus
echo 'Настоящая заморозка cgroup v2 проверена'
