# Общие куски сборки. Подключается через source из каталога agos/.

MINIROOT_URL="https://dl-cdn.alpinelinux.org/alpine/v3.25/releases/x86_64/alpine-minirootfs-3.25.1-x86_64.tar.gz"
MINIROOT_SHA="b1382140c8e6c1b83d2aa7a1e2f1ea96d049110e9e75f79ea64af63ec0fa5a53"
BUILD_EPOCH=1798070400 # 24.12.2026, время файлов в образе

die() {
	echo "agos: $*" >&2
	exit 1
}

ensure_toolroot() {
	tool="$1"
	if [ -x "$tool/sbin/apk" ]; then
		return 0
	fi
	mkdir -p "$tool" "$AGOS_ROOT/.build"
	tar="$AGOS_ROOT/.build/alpine-minirootfs-3.25.1-x86_64.tar.gz"
	if [ ! -f "$tar" ]; then
		curl -fL --retry 3 --max-time 180 -o "$tar.partial" "$MINIROOT_URL"
		mv "$tar.partial" "$tar"
	fi
	echo "$MINIROOT_SHA  $tar" | sha256sum -c -
	tar --no-same-owner -C "$tool" -xzf "$tar"
	cp /etc/resolv.conf "$tool/etc/resolv.conf"
}

# Рабочая папка лежит внутри корня сборки обычным каталогом, поэтому
# репозиторий в chroot не подключается. Прежние сборки подключали его целиком
# и не отключали: тогда rm -rf .build стирал и репозиторий. Снимаем остаток.
mounts_under() {
	python3 - "$1" <<'PY'
import os
import re
import sys

top = os.path.realpath(sys.argv[1])
points = []
with open("/proc/self/mountinfo", encoding="utf-8") as f:
    for line in f:
        point = re.sub(r"\\([0-7]{3})", lambda m: chr(int(m[1], 8)), line.split(" ")[4])
        if point == top or point.startswith(top + "/"):
            points.append(point)
for point in reversed(points):
    print(point)
PY
}

# Список читается заново после каждого umount: при общем распространении
# подключений (обычный Ubuntu) одно снятие убирает сразу несколько.
drop_mounts() {
	dir="$1"
	while point=$(mounts_under "$dir" | head -n 1) && [ -n "$point" ]; do
		umount "$point" || die "не отключается $point, папку $dir не удалять"
	done
	points=$(mounts_under "$dir") || die "не читается список подключений, папку $dir не удалять"
	[ -z "$points" ] || die "внутри $dir остались подключения, папку не удалять"
}

# Команда в корне сборки. Все подключения живут в отдельном пространстве
# имён и исчезают вместе с командой, поэтому забыть их снять нельзя.
# Корень подключён сам к себе: иначе скрипты пакетов apk не запускаются.
in_tool() {
	unshare --mount --propagation private /bin/sh -c '
		set -e
		tool=$1
		shift
		mount --bind "$tool" "$tool"
		cd "$tool"
		mount -t proc proc proc
		mount --rbind /dev dev
		exec chroot . "$@"
	' sh "$TOOL" "$@"
}

tool_sh() {
	in_tool /bin/sh -c "export PATH=/usr/sbin:/usr/bin:/sbin:/bin; $*"
}
