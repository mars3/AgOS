# Выполняется внутри контейнера Alpine, см. tests/browser_alpine.sh
apk add --no-cache -q python3 firefox-esr
python3 - <<'PROBE'
import sys; sys.path.insert(0,'/repo/build')
from browser import read_jar
from pathlib import Path
for o in ('browser/omni.ja','omni.ja'):
  for n,b in read_jar(Path('/usr/lib/firefox-esr')/o):
    if n.endswith('built_in_addons.json'): print('PP',o,n,b.decode()[:3000])
    if 'builtin-addons' in n and n.count('/')<8 or n.endswith('chrome.manifest'): print('PF',o,n,len(b))
    if 'builtin-addons/newtab/manifest.json' in n: print(b.decode())
    if n.endswith('XPIProvider.sys.mjs'):
      L=b.decode().split('\n')
      for i,l in enumerate(L):
        if 'built_in_addons' in l or 'builtInAddons' in l or 'BUILTIN' in l or 'res_url' in l: print('PX',i,l[:180])
      j=[i for i,l in enumerate(L) if 'res_url' in l]
      if j: print('\n'.join('PY '+x for x in L[max(0,j[0]-60):j[0]+60]))
PROBE
exit 1
