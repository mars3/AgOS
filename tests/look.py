import re,sys; sys.path.insert(0,'/repo/build')
from browser import read_jar
from pathlib import Path
app=Path('/usr/lib/firefox-esr')
for o in ('browser/omni.ja','omni.ja'):
    for n,b in read_jar(app/o):
        if re.search(r'(?i)kit|fox|mascot|illustration',n.rpartition('/')[2]) and n.endswith(('svg','png','webp','avif')): print('IMG',o,n,len(b))
        if n.endswith(('preferences.xhtml','preferences/main.inc.xhtml')): print('PREF',n,re.findall(r'id="([^"]*)"',b.decode())[:60])
        if n.endswith('activity-stream.css'): print('NT',sorted(set(re.findall(rb'--newtab[\w-]*|--[\w-]*top-?sites?[\w-]*',b))))
        if n.endswith(('.mjs','.js','.xhtml')) and re.search(rb'redesign.{0,40}(banner|promo)|kit-[a-z]+',b): print('JS',n,set(re.findall(rb'''[^"\'\s]*(?:kit-[a-z-]+|redesign[\w-]*(?:banner|promo)[\w-]*)[^"\'\s]*''',b)))
