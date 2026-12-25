#!/usr/bin/env python3
"""Чем «Файлы» откроют файл с таким окончанием. Тип берётся из базы shared-mime-info, как это делает rustyfiles."""

import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
GLOBS = Path(sys.argv[1] if len(sys.argv) > 1 else "/usr/share/mime/globs2")
WANT = {
    "agos-browser": "pdf html htm png jpg jpeg gif webp svg bmp",
    "agos-player": "mp4 m4v mkv webm mov avi mpg mpeg 3gp ogv flv wmv mp3 m4a aac flac ogg oga opus wav wma aiff",
    "agos-editor": "txt md csv log json xml yaml yml sh py css js srt",
    "agos-office": "doc docx docm dotx xls xlsx xlsm xlsb xltx ppt pps pptx pptm ppsx potx odt ott ods ots odp otp rtf vsdx",
}

default = {}
for line in (ROOT / "files/mimeapps.list").read_text(encoding="utf-8").splitlines():
    if "=" in line and not line.startswith("#"):
        mime, app = line.split("=")
        assert mime not in default, f"{mime} назван дважды"
        default[mime] = app.removesuffix(".desktop")

types: dict[str, tuple[int, str]] = {}
for line in GLOBS.read_text(encoding="utf-8").splitlines():
    if line.startswith("#"):
        continue
    weight, mime, glob = line.split(":")[:3]
    if glob.startswith("*.") and int(weight) > types.get(glob[2:], (-1, ""))[0]:
        types[glob[2:]] = (int(weight), mime)

bad = []
for app, extensions in WANT.items():
    for ext in extensions.split():
        mime = types.get(ext, (0, "нет типа"))[1]
        if default.get(mime) != app:
            bad.append(f".{ext} ({mime}): {default.get(mime)}, а нужен {app}")
assert not bad, "\n" + "\n".join(bad)
for app in WANT:
    folder = {"agos-browser": "browser", "agos-player": "apps/player", "agos-editor": "apps/editor", "agos-office": "apps/genoffice"}[app]
    assert (ROOT / folder / f"{app}.desktop").is_file()
print("openers: хорошо")
