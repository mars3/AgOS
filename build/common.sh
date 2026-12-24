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

mount_one() {
	src="$1"
	dest="$2"
	mkdir -p "$src" "$dest"
	if ! mountpoint -q "$dest"; then
		mount --bind "$src" "$dest"
	fi
}

# В chroot видны только build/, image/, .build/stage и .packages.
# Корень репозитория сюда не подключается: раньше он монтировался внутрь
# .build/alpine, и удаление .build сносило через эту точку сам git.
bind_work() {
	tool="$1"
	if mountpoint -q "$tool/work"; then
		umount "$tool/work" || die "не снято старое подключение $tool/work; каталог сборки не удаляю"
	fi
	mkdir -p "$AGOS_ROOT/.build/stage" "$AGOS_ROOT/.packages" \
		"$tool/work/build" "$tool/work/image" "$tool/work/stage" "$tool/work/packages"
	mount_one "$AGOS_ROOT/build" "$tool/work/build"
	mount_one "$AGOS_ROOT/image" "$tool/work/image"
	mount_one "$AGOS_ROOT/.build/stage" "$tool/work/stage"
	mount_one "$AGOS_ROOT/.packages" "$tool/work/packages"
}

bind_devnode() {
	node="$1"
	dest="$2"
	mkdir -p "$(dirname "$dest")"
	if [ ! -e "$dest" ]; then
		touch "$dest"
	fi
	if ! mountpoint -q "$dest"; then
		mount --bind "$node" "$dest"
	fi
}

# cryptsetup читает /dev/urandom. Весь /dev в этот корень примонтировать нельзя.
prepare_tool_devs() {
	tool="$1"
	bind_devnode /dev/null "$tool/dev/null"
	bind_devnode /dev/zero "$tool/dev/zero"
	bind_devnode /dev/urandom "$tool/dev/urandom"
	bind_devnode /dev/random "$tool/dev/random"
	mkdir -p "$tool/dev/mapper"
	if ! mountpoint -q "$tool/dev/mapper"; then
		mount --bind /dev/mapper "$tool/dev/mapper" || true
	fi
}

tool_sh() {
	chroot "$TOOL" /bin/sh -c "export PATH=/usr/sbin:/usr/bin:/sbin:/bin; $*"
}

# Ставит в .build/stage/rootfs ровно файлы из lock. Сеть нужна только если
# файла с тем же sha256 ещё нет в .packages.
install_locked_root() {
	lock="$1"
	stage="$AGOS_ROOT/.build/stage"
	root="$stage/rootfs"
	cache="$AGOS_ROOT/.packages"
	legacy="$AGOS_ROOT/.build/apk-cache"
	list="$stage/apk.list"
	missing="$stage/apk.missing"
	empty="$stage/repositories.empty"
	mkdir -p "$cache" "$stage"
	rm -rf "$root"
	mkdir -p "$root"
	: > "$empty"
	resolve_locked_apks "$lock" "$cache" "$legacy" "$list" "$missing"
	if [ -s "$missing" ]; then
		echo "agos: в .packages нет пакетов из $(basename "$lock"), качаю"
		while read -r name ver _digest; do
			[ -n "${name:-}" ] || continue
			tool_sh "apk fetch --output /work/packages --repositories-file /work/build/repositories $name=$ver" \
				|| tool_sh "apk fetch --output /work/packages --repositories-file /work/build/repositories $name" \
				|| die "не скачался $name=$ver"
		done < "$missing"
		resolve_locked_apks "$lock" "$cache" "$legacy" "$list" "$missing"
	fi
	if [ -s "$missing" ]; then
		die "скачанные пакеты не совпали с $(basename "$lock")"
	fi
	[ -s "$list" ] || die "пустой список пакетов"
	set +e
	tool_sh "apk add --root /work/stage/rootfs --initdb \
		--keys-dir /etc/apk/keys \
		--repositories-file /work/stage/repositories.empty \
		\$(tr '\n' ' ' < /work/stage/apk.list)"
	set -e
}

resolve_locked_apks() {
	python3 - "$@" <<'PY'
import hashlib
import sys
from pathlib import Path

lock, cache, legacy, list_path, missing_path = map(Path, sys.argv[1:])
want = []
for line in lock.read_text(encoding="utf-8").splitlines():
    line = line.strip()
    if not line or line.startswith("#"):
        continue
    name, ver, digest = line.split()
    want.append((name, ver, digest))

def match(directory: Path, name: str, ver: str, digest: str):
    if not directory.is_dir():
        return None
    for path in sorted(directory.glob(f"{name}-{ver}*.apk")):
        if hashlib.sha256(path.read_bytes()).hexdigest() == digest:
            return path
    return None

found = []
miss = []
for name, ver, digest in want:
    path = match(cache, name, ver, digest) or match(legacy, name, ver, digest)
    if path is None:
        miss.append((name, ver, digest))
        continue
    if path.parent != cache:
        target = cache / path.name
        if not target.exists():
            target.write_bytes(path.read_bytes())
        path = target
    found.append(f"/work/packages/{path.name}")
list_path.write_text("\n".join(found) + ("\n" if found else ""), encoding="utf-8")
missing_path.write_text("".join(f"{n} {v} {d}\n" for n, v, d in miss), encoding="utf-8")
print(f"lock: в кэше {len(found)}, нет {len(miss)}")
PY
}
