# Внутри контейнера Alpine, вызывает tests/gpu_alpine.sh.
sh /repo/gpu/build.sh /repo/gpu /out/cache /out/tree "$KERNEL"
apk add -q --no-cache libx11 libxext libdrm wayland-libs-client wayland-libs-server mesa-gbm mesa-egl mesa-gles mesa-dri-gallium \
	mesa-vulkan-swrast vulkan-loader vulkan-tools mesa-utils python3 kmod file

echo "== модуль ядра"
mods=$(ls -d /out/tree/lib/modules/*)
for ko in "$mods"/extra/nvidia/*.ko.gz; do modinfo -F vermagic "$ko"; done
ls -la "$mods/extra/nvidia"

echo "== TLS и потребности библиотек"
for so in /out/tree/usr/lib/nvidia/*.so.* /out/tree/usr/lib/nvidia/gl/*.so.*; do
	[ -L "$so" ] && continue
	echo "$(basename "$so"): $(readelf -lW "$so" | awk '$1 == "TLS" { print "TLS", $6, "выравнивание", $8 }') $(readelf -d "$so" | grep -c STATIC_TLS || true) $(readelf -d "$so" | sed -n 's/.*NEEDED.*\[\(.*\)\]/\1/p' | tr '\n' ' ')"
done

echo "== слабые ссылки, которых нет ни в musl, ни в gcompat"
nm -D --defined-only /out/tree/usr/lib/nvidia/ld-musl-x86_64.so.1 /out/tree/usr/lib/nvidia/libgcompat.so.0 | awk 'NF == 3 { print $3 }' | sed 's/@.*//' | sort -u > /tmp/have
for so in /out/tree/usr/lib/nvidia/libnvidia-*.so.* /out/tree/usr/lib/nvidia/lib*_nvidia.so.*; do
	[ -L "$so" ] || nm -D --undefined-only "$so" | awk '$1 == "w" { print $2 }' | sed 's/@.*//'
done | sort -u | comm -23 - /tmp/have | tr '\n' ' '
echo

cp -a /out/tree/usr/. /usr/
gcc -O2 -o /tmp/open_all /repo/tests/gpu/open_all.c
gcc -O2 -o /tmp/glibc_lib_test /repo/tests/gpu/glibc_lib_test.c

echo "== с обычной libc и без пути ничего не меняется"
vulkaninfo --summary 2>&1 | tee /tmp/before | grep deviceName
grep -q llvmpipe /tmp/before

echo "== своя libc"
mkdir -p /run/agos
mount --bind /usr/lib/nvidia/ld-musl-x86_64.so.1 /lib/ld-musl-x86_64.so.1
ln -sf /run/agos/ld.path /etc/ld-musl-x86_64.path
python3 -c 'import ssl, threading, json; print("python работает")'

echo "== экран рисует другая карта"
echo /usr/lib/nvidia:/lib:/usr/local/lib:/usr/lib > /run/agos/ld.path
/tmp/glibc_lib_test /out/glibc_lib.so
cd /usr/lib/nvidia
/tmp/open_all $(find . -maxdepth 1 -name '*.so.*' ! -type l ! -name 'ld-musl*' | sed 's|^\./||') /usr/lib/gbm/nvidia-drm_gbm.so
vulkaninfo --summary 2>&1 | tee /tmp/hybrid | grep deviceName
grep -q llvmpipe /tmp/hybrid
EGL_PLATFORM=surfaceless eglinfo -B 2>&1 | grep -m1 -i 'mesa'

echo "== экран рисует NVIDIA"
echo /usr/lib/nvidia/gl:/usr/lib/nvidia:/lib:/usr/local/lib:/usr/lib > /run/agos/ld.path
/tmp/open_all $(cd gl && ls | grep '\.so\.') libGLX_nvidia.so.0 libEGL_nvidia.so.0
# Карты нет, поэтому список устройств пуст, но программа не падает.
eglinfo -B > /tmp/egl 2>&1 || [ $? -lt 128 ]
cat /tmp/egl | head -n 25
echo "== готово"
