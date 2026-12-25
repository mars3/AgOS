set +e
E=https://dl-cdn.alpinelinux.org/alpine/edge
R="--repositories-file /dev/null -X $E/main -X $E/community -X $E/testing"
apk add -q $(grep -vE '^(linux-lts|libreoffice)' /repo/build/world) binutils grim >/dev/null
mkdir /e /o; cd /e
apk update -q $R
apk fetch -q $R electron electron-lang
apk fetch -q $R libcrc32c crc32c double-conversion harfbuzz-subset hdrhistogram-c llhttp minizip openh264 libxml2 libxslt
ls -l *.apk
for f in *.apk; do tar -xzf $f -C /o 2>/dev/null; done
readelf -d /o/usr/lib/electron/electron | grep -iE 'r(un)?path'
ls -l /o/usr/lib/electron | head -40; cat /o/usr/bin/electron | head -8
export LD_LIBRARY_PATH=/o/usr/lib/electron:/o/usr/lib
echo '--- ldd'; ldd /o/usr/lib/electron/electron 2>&1 | grep -iE 'error|not found|/o/'
ELECTRON_RUN_AS_NODE=1 /o/usr/lib/electron/electron -p 'JSON.stringify(process.versions)'
