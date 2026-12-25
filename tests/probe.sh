E=https://dl-cdn.alpinelinux.org/alpine/edge
apk add -q $(cat /repo/build/world | grep -vE '^(linux-lts|libreoffice)') || true
mkdir /e; cd /e
apk fetch --repositories-file /dev/null -X $E/main -X $E/community -X $E/testing electron electron-lang
ls -l; mkdir x; for f in *.apk; do tar -xzf $f -C x 2>/dev/null; done
find x -type f | head -60; du -sm x
apk add -q binutils scanelf || apk add -q binutils
for b in $(find x -type f -perm -100); do readelf -d $b 2>/dev/null | sed -n 's/.*NEEDED.*\[\(.*\)\]/\1/p'; done | sort -u > need
for l in $(cat need); do [ -e /usr/lib/$l ] || [ -e /lib/$l ] || find x -name "$l" | grep -q . || echo "НЕТ: $l"; done
echo ---; ls /usr/lib/libxml2.so* /usr/lib/libxslt.so* /usr/lib/libav*.so* /usr/lib/libicu* /usr/lib/libhdr* /usr/lib/libllhttp* 2>&1
for l in /usr/lib/*.so*; do readelf -d $l 2>/dev/null | grep -q 'NEEDED.*libxml2' && echo "xml2: $l"; done
echo; apk add --simulate -X $E/main -X $E/community -X $E/testing electron 2>&1 | tail -60
