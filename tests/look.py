import re,sys; sys.path.insert(0,'/repo/build')
from browser import read_jar
from pathlib import Path
app=Path('/usr/lib/firefox-esr')
for o in ('browser/omni.ja','omni.ja'):
  for n,b in read_jar(app/o):
    if 'illustration' in n: print('IL',n,len(b))
    if n.endswith('/preferences/main.js'): print('\n'.join('MM '+l for l in b.decode().split('\n')[595:665]))
    if n.endswith('widgets/setting-pane.mjs'): print('\n'.join('MM '+l for l in b.decode().split('\n')[165:330]))
