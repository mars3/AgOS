#!/bin/sh
# Закрытый драйвер NVIDIA для AgOS (ADR 0040). Запускается внутри Alpine:
#   gpu/build.sh КАТАЛОГ_РЕПОЗИТОРИЯ/gpu РАБОЧИЙ_КАТАЛОГ КУДА ПАКЕТ_ЯДРА
# В КУДА появляется дерево файлов для корня системы. Файлы NVIDIA кладутся без
# изменений: этого требует лицензия. Под musl их запускает своя копия libc.
set -eu

src=$1 work=$2 out=$3 kernel=$4
. "$src/versions"

fetch() { # sha256 или sha512, имя, адреса по очереди
	sum=sha256sum
	[ ${#1} -eq 64 ] || sum=sha512sum
	want=$1 file=$work/$2
	shift 2
	for url in "$@"; do
		if echo "$want  $file" | $sum -c -s 2>/dev/null; then return; fi
		curl -fL --retry 2 --connect-timeout 20 --max-time 900 -sS -o "$file" "$url" || true
	done
	echo "$want  $file" | $sum -c -
}

mkdir -p "$work"
rm -rf "$out"
dir=$out/usr/lib/nvidia
mkdir -p "$dir/gl"

apk add --no-cache -q bash curl build-base linux-headers patch xz zstd kmod elfutils-dev openssl-dev perl \
	libucontext-dev musl-obstack-dev "linux-lts-dev=$kernel"

echo "gpu: libc с поддержкой библиотек NVIDIA"
fetch "$MUSL_SHA" musl.tar.gz "$ALPINE_SOURCES/musl-$MUSL.tar.gz" "https://musl.libc.org/releases/musl-$MUSL.tar.gz"
rm -rf "$work/musl"
mkdir "$work/musl"
tar -xzf "$work/musl.tar.gz" -C "$work/musl" --strip-components=1
for p in "$src"/patches/alpine/*.patch "$src"/patches/*.patch; do
	patch -d "$work/musl" -p1 -s < "$p"
done
(
	cd "$work/musl"
	# Как в пакете Alpine: GCC собирает эти функции быстрее ручных.
	rm src/string/x86_64/memcpy.s src/string/x86_64/memmove.s
	CFLAGS="-DLIBC_NVIDIA_BUILD" LDFLAGS="-Wl,-soname,libc.musl-x86_64.so.1" ./configure --prefix=/usr --syslibdir=/lib --disable-static > /dev/null
	make -s -j"$(nproc)" lib/libc.so > /dev/null
)
install -m 0755 "$work/musl/lib/libc.so" "$dir/ld-musl-x86_64.so.1"
strip -g "$dir/ld-musl-x86_64.so.1"

echo "gpu: gcompat"
fetch "$GCOMPAT_SHA" gcompat.tar.gz "$ALPINE_SOURCES/gcompat-$GCOMPAT.tar.gz" "https://git.adelielinux.org/adelie/gcompat/-/archive/$GCOMPAT/gcompat-$GCOMPAT.tar.gz"
rm -rf "$work/gcompat"
mkdir "$work/gcompat"
tar -xzf "$work/gcompat.tar.gz" -C "$work/gcompat" --strip-components=1
# Список исходников перечислен в Makefile, поэтому дописываем к готовому файлу.
cat "$src/gcompat_extra.c" "$work/gcompat/libgcompat/utmp.c" > "$work/utmp.c"
mv "$work/utmp.c" "$work/gcompat/libgcompat/utmp.c"
make -s -C "$work/gcompat" WITH_LIBUCONTEXT=1 WITH_OBSTACK=musl-obstack LINKER_PATH=/lib/ld-musl-x86_64.so.1 LOADER_NAME=ld-linux-x86-64.so.2 libgcompat.so.0
install -m 0755 "$work/gcompat/libgcompat.so.0" "$dir/"
# Её соседи по пакетам Alpine. В образе их может не быть.
for name in $(readelf -d "$dir/libgcompat.so.0" | sed -n 's/.*NEEDED.*\[\(.*\)\]/\1/p'); do
	case "$name" in libc.*) ;; *) install -m 0755 "$(find /lib /usr/lib -name "$name" | head -n 1)" "$dir/$name" ;; esac
done

echo "gpu: драйвер NVIDIA $NVIDIA"
fetch "$NVIDIA_SHA" nvidia.run "https://download.nvidia.com/XFree86/Linux-x86_64/$NVIDIA/NVIDIA-Linux-x86_64-$NVIDIA.run" "https://us.download.nvidia.com/XFree86/Linux-x86_64/$NVIDIA/NVIDIA-Linux-x86_64-$NVIDIA.run"
rm -rf "$work/nvidia"
(cd "$work" && sh nvidia.run --extract-only --target nvidia > /dev/null)

lib() { # файл, каталог: сам файл и ссылка по его SONAME
	[ -f "$work/nvidia/$1" ] || { echo "gpu: в драйвере нет $1" >&2; exit 1; }
	install -m 0755 "$work/nvidia/$1" "$2/$1"
	soname=$(readelf -d "$2/$1" | sed -n 's/.*SONAME.*\[\(.*\)\]/\1/p')
	if [ -n "$soname" ] && [ "$soname" != "$1" ]; then ln -sf "$1" "$2/$soname"; fi
}
for name in libEGL_nvidia libGLESv1_CM_nvidia libGLESv2_nvidia libGLX_nvidia libnvidia-allocator libnvidia-eglcore \
	libnvidia-glcore libnvidia-glsi libnvidia-glvkspirv libnvidia-gpucomp libnvidia-tls; do
	lib "$name.so.$NVIDIA" "$dir"
done
for name in libnvidia-egl-wayland libnvidia-egl-gbm; do
	lib "$(cd "$work/nvidia" && ls -d $name.so.*.*.*)" "$dir"
done
# Общие имена EGL и GLES: их разводит GLVND. Каталог отдельный, потому что на
# ноутбуке с картой Intel экран рисует Mesa, и её libEGL заслонять нельзя.
for name in libEGL libGLESv1_CM libGLESv2 libGL libGLX libOpenGL libGLdispatch; do
	lib "$(cd "$work/nvidia" && ls -d $name.so.* | head -n 1)" "$dir/gl"
done

put() { install -D -m 0644 "$work/nvidia/$1" "$out/$2/$1"; }
put nvidia_icd.json usr/share/vulkan/icd.d
put 10_nvidia.json usr/share/glvnd/egl_vendor.d
put 10_nvidia_wayland.json usr/share/egl/egl_external_platform.d
put 15_nvidia_gbm.json usr/share/egl/egl_external_platform.d
put LICENSE usr/share/licenses/nvidia
mkdir -p "$out/usr/lib/gbm"
ln -s ../nvidia/libnvidia-allocator.so.1 "$out/usr/lib/gbm/nvidia-drm_gbm.so"

echo "gpu: модуль ядра"
set -- /usr/src/linux-headers-*-lts
uname=${1#/usr/src/linux-headers-}
# objtool из пакета заводит себе слишком маленький стек для сигналов и на
# процессорах с AVX-512 отказывается работать. Нужен он только для отчёта о сбоях.
if [ ! -e "$1/tools/objtool/objtool.bin" ]; then
	echo 'int sigaltstack(const void *new, void *old) { (void)new; (void)old; return 0; }' | gcc -shared -fPIC -o /usr/lib/no-sigaltstack.so -xc -
	mv "$1/tools/objtool/objtool" "$1/tools/objtool/objtool.bin"
	printf '#!/bin/sh\nLD_PRELOAD=/usr/lib/no-sigaltstack.so exec "$0.bin" "$@"\n' > "$1/tools/objtool/objtool"
	chmod +x "$1/tools/objtool/objtool"
fi
make -s -C "$work/nvidia/kernel" -j"$(nproc)" SYSSRC="$1" KERNEL_UNAME="$uname" modules > "$work/module.log" 2>&1 || { tail -n 60 "$work/module.log" >&2; exit 1; }
mods=$out/lib/modules/$uname/extra/nvidia
mkdir -p "$mods"
for name in nvidia nvidia-modeset nvidia-drm nvidia-uvm; do
	strip -g -o "$mods/$name.ko" "$work/nvidia/kernel/$name.ko"
	gzip -9 "$mods/$name.ko"
done
echo "$NVIDIA" > "$dir/version"
du -sm "$out"
