set +e
E=https://dl-cdn.alpinelinux.org/alpine/edge
apk add -q $(cat /repo/build/world | grep -vE '^(linux-lts|libreoffice)') binutils grim >/dev/null
for l in libcrc32c.so.1 libdouble-conversion.so.3 libharfbuzz-subset.so.0 libhdr_histogram.so.6 libllhttp.so.9.4 libminizip.so.1 libopenh264.so.8 libxml2.so.16 libxslt.so.1; do echo "$l: $(apk search -x so:$l) | edge: $(apk search --repositories-file /dev/null -X $E/main -X $E/community -x so:$l)"; done
mkdir /e; cd /e
for l in libcrc32c.so.1 libdouble-conversion.so.3 libharfbuzz-subset.so.0 libhdr_histogram.so.6 libllhttp.so.9.4 libminizip.so.1 libopenh264.so.8 libxml2.so.16; do apk add -q so:$l || miss="$miss $l"; done
echo "нет в 3.25:$miss"
apk update -q --repositories-file /dev/null -X $E/main -X $E/community -X $E/testing
for l in $miss libxslt.so.1; do apk fetch --repositories-file /dev/null -X $E/main -X $E/community $(apk search --repositories-file /dev/null -X $E/main -X $E/community -x so:$l | sed 's/-[0-9][^-]*-r[0-9]*$//' | head -1); done
apk fetch -q --repositories-file /dev/null -X $E/testing electron electron-lang
ls; for f in *.apk; do tar -xzf $f -C / 2>/dev/null; done
readelf -d /usr/lib/electron/electron | grep -iE 'r(un)?path'
ls -l /usr/lib/electron | head -40; cat /usr/bin/electron | head -5
ldd /usr/lib/electron/electron 2>&1 | grep -iE 'error|not found'
ELECTRON_RUN_AS_NODE=1 /usr/lib/electron/electron -p 'JSON.stringify(process.versions)'
