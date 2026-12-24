# Общие куски сборки. Подключается через source из каталога agos/.

MINIROOT_URL="https://dl-cdn.alpinelinux.org/alpine/v3.25/releases/x86_64/alpine-minirootfs-3.25.1-x86_64.tar.gz"
MINIROOT_SHA="b1382140c8e6c1b83d2aa7a1e2f1ea96d049110e9e75f79ea64af63ec0fa5a53"
ROOT_UUID="a605da7a-1111-4250-8000-000000000001"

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

bind_work() {
	tool="$1"
	mkdir -p "$tool/work"
	if ! mountpoint -q "$tool/work"; then
		mount --bind "$AGOS_ROOT" "$tool/work"
	fi
}

tool_sh() {
	chroot "$TOOL" /bin/sh -c "export PATH=/usr/sbin:/usr/bin:/sbin:/bin; $*"
}
