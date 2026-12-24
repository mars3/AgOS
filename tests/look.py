import re,sys; sys.path.insert(0,'/repo/build')
from browser import read_jar
from pathlib import Path
app=Path('/usr/lib/firefox-esr')
for n,b in read_jar(app/'browser/omni.ja'):
    if '/preferences/' in n and n.endswith(('js','mjs','xhtml')):
        L=b.decode().split('\n')
        for i,l in enumerate(L):
            if re.search(r'redesign-promo|redesignPromo|kit-concerned|kit-happy|policies-container|efaultBrowser.*(group|Group)|(group|Group).*efaultBrowser',l): print('PP',n.rpartition('/')[2],i,l.strip()[:200])
    if n.endswith('activity-stream.css'):
        t=b.decode()
        for m in list(re.finditer(r'[^{}]*(tile|top-site-icon|icon-wrapper)[^{}]*\{[^{}]*background[^{}]*\}',t))[:12]: print('TT',re.sub(r'\s+',' ',m[0])[:400])
