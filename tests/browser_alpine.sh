#!/bin/bash
set -euo pipefail
docker run --rm -i alpine:3.25.1 sh -u <<'IN'
apk update -q
echo "== search"; apk search -x firefox firefox-esr; apk search firefox | sort; apk search langpack; apk search -e hunspell-ru hunspell-ru-ru
apk info -s firefox firefox-esr; apk info -R firefox firefox-esr
apk info > /tmp/before; du -sk / --exclude=/proc --exclude=/sys 2>/dev/null
apk add --no-cache labwc mesa-dri-gallium >/dev/null; df -k / | tail -1
apk add --simulate firefox | tail -80
apk add --no-cache firefox; df -k / | tail -1
echo "== files"; apk info -L firefox | grep -v '^$'
ls -laR /usr/lib/firefox | head -80
cat /usr/lib/firefox/application.ini /usr/lib/firefox/platform.ini; cat /usr/bin/firefox | head -20; cat /usr/share/applications/firefox*.desktop | head -30
find / -path /proc -prune -o -name 'policies*' -print -o -name '*distribution*' -print 2>/dev/null | grep -i -v '^/sys' | head
apk add --no-cache unzip python3 >/dev/null
for o in /usr/lib/firefox/omni.ja /usr/lib/firefox/browser/omni.ja; do echo "== $o"; unzip -l $o 2>/dev/null | grep -i -E 'brand|/locale-|multilocale|res/' | head -80; done
python3 - <<'P'
import zipfile
for o in ("/usr/lib/firefox/omni.ja","/usr/lib/firefox/browser/omni.ja"):
    try:
        z=zipfile.ZipFile(o); print(o,len(z.namelist()))
        for n in z.namelist():
            if "branding" in n and n.endswith((".ftl",".properties",".dtd",".css",".js")) or n.endswith("multilocale.txt"): print("--",n); print(z.read(n).decode()[:3000])
            if "defaults/pref" in n: print("--",n,len(z.read(n)))
    except Exception as e: print("ZIP",o,repr(e))
P
strings /usr/lib/firefox/libxul.so 2>/dev/null | grep -E '/etc/firefox|MOZ_REQUIRE_SIGNING' | head
adduser -D u; su u -c 'cd; firefox --version; timeout 60 firefox --headless --screenshot /tmp/a.png about:support; ls -la /tmp/a.png'
IN
