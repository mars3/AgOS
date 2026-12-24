#!/bin/bash
set -euo pipefail
cat > /tmp/ja.py <<'P'
import struct,sys,zlib
def entries(path):
    b=open(path,"rb").read()
    eo=b.rfind(b"PK\5\6"); n,size,off=struct.unpack("<HII",b[eo+10:eo+20])
    p=off
    for _ in range(n):
        assert b[p:p+4]==b"PK\1\2",(p,b[p:p+4])
        meth,=struct.unpack("<H",b[p+10:p+12]); cs,us,nl,xl,cl=struct.unpack("<IIHHH",b[p+20:p+34]); lo,=struct.unpack("<I",b[p+42:p+46])
        name=b[p+46:p+46+nl].decode(); nl2,xl2=struct.unpack("<HH",b[lo+26:lo+30]); d=b[lo+30+nl2+xl2:][:cs]
        yield name,meth,(zlib.decompress(d,-15) if meth==8 else d)
        p+=46+nl+xl+cl
import collections
p=sys.argv[1]; want=sys.argv[2:]
c=collections.Counter()
for n,m,d in entries(p):
    c[m]+=1
    if any(w in n for w in want):
        print("=====",n,len(d))
        if n.endswith((".ftl",".properties",".css",".js",".json",".txt",".svg",".xhtml",".inc")): print(d.decode())
print(c)
P
docker run --rm -i -v /tmp/ja.py:/ja.py:ro alpine:3.25.1 sh -u <<'IN' > /tmp/out.txt 2>&1
apk update -q
apk add --no-cache -q firefox-esr firefox-esr-intl python3
apk info -s firefox-esr-intl icu-data-full font-liberation font-noto adwaita-icon-theme gtk+3.0-lang adwaita-icon-theme-dev
apk search font-noto | sort | head -5; apk search font-liberation gtk+3.0-lang grim wtype wlrctl
apk info -L firefox-esr | grep -v libmoz; apk info -L firefox-esr-intl | grep -E 'ru|/en|be' ; apk info -L firefox-esr-intl | wc -l
cat /usr/bin/firefox-esr | head; ls -la /usr/lib/firefox-esr/distribution /usr/lib/firefox-esr/browser; cat /usr/lib/firefox-esr/distribution/* /usr/lib/firefox-esr/browser/defaults/preferences/*.js
O=/usr/lib/firefox-esr
python3 /ja.py $O/browser/omni.ja branding/ firefox-branding | cut -c1-400
python3 /ja.py $O/omni.ja toolkit/branding multilocale
X=$(find / -name '*langpack-ru@*' 2>/dev/null | head -1); echo "$X"
python3 -c "
import zipfile,sys
z=zipfile.ZipFile('$X')
print([n for n in z.namelist() if 'META' in n or 'manifest' in n])
print(z.read('manifest.json').decode()[:1500])
for n in z.namelist():
    if 'brand' in n: print('=====',n); print(z.read(n).decode(errors='replace')[:6000])
"
echo "=== CSS"
python3 /ja.py $O/browser/omni.ja skin/classic/browser/tabbrowser/tabs.css skin/classic/browser/browser.css skin/classic/browser/browser-shared.css skin/classic/browser/browser-colors.css skin/classic/browser/toolbarbuttons.css skin/classic/browser/toolbarbutton-icons.css skin/classic/browser/urlbar-searchbar.css skin/classic/browser/urlbarView.css skin/classic/browser/urlbar/urlbar.css skin/classic/browser/navigator skin/classic/browser/toolbar | base64 -w 0 > /dev/null
python3 /ja.py $O/browser/omni.ja skin/classic/browser/ | grep '^=====' | grep css
python3 /ja.py $O/browser/omni.ja skin/classic/browser/tabbrowser/tabs.css skin/classic/browser/browser-shared.css skin/classic/browser/browser-colors.css skin/classic/browser/toolbarbuttons.css skin/classic/browser/urlbar | gzip -9 | base64 -w 0 > /tmp/css; echo "CSSB64 $(cat /tmp/css)"
python3 /ja.py $O/omni.ja skin/classic/global/design-system skin/classic/global/global-shared.css skin/classic/global/menu | gzip -9 | base64 -w 0 > /tmp/css; echo "CSSB65 $(cat /tmp/css)"
IN
cat /tmp/out.txt
