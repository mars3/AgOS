#!/usr/bin/env python3
"""Своё имя и свои значки в браузере.

Mozilla разрешает менять Firefox, но не разрешает раздавать изменённый под её
именем и логотипом (docs/adr/0019-browser.md). Код браузера не трогаем:
заменяются только файлы каталогов branding в omni.ja и в языковом пакете.
"""

from __future__ import annotations

import re
import struct
import sys
import zipfile
import zlib
from pathlib import Path

NAME = "Браузер AgOS"
NOTICE = (
    "Браузер AgOS основан на открытом коде Mozilla Firefox ESR (MPL 2.0) и изменён: "
    "другое имя, вид и настройки. Проект не связан с Mozilla. Firefox — товарный знак Mozilla Foundation."
)
TERMS = {
    "-brand-shorter-name": NAME,
    "-brand-short-name": NAME,
    "-brand-shortcut-name": NAME,
    "-brand-full-name": NAME,
    "-brand-product-name": NAME,
    "-vendor-short-name": "AgOS",
}
CASES = {"genitive": "Браузера", "dative": "Браузеру", "accusative": "Браузер", "instrumental": "Браузером", "prepositional": "Браузере"}
DATE = (2026, 12, 24, 0, 0, 0)


def read_jar(path: Path) -> list[tuple[str, bytes]]:
    """Файлы архива. Оглавление omni.ja стоит в начале, поэтому zipfile его не открывает."""
    data = path.read_bytes()
    end = data.rfind(b"PK\5\6")
    count, _, at = struct.unpack("<HII", data[end + 10 : end + 20])
    files = []
    for _ in range(count):
        if data[at : at + 4] != b"PK\1\2":
            raise SystemExit(f"{path}: непонятный архив")
        method = struct.unpack("<H", data[at + 10 : at + 12])[0]
        packed, _, name_len, extra, comment = struct.unpack("<IIHHH", data[at + 20 : at + 34])
        local = struct.unpack("<I", data[at + 42 : at + 46])[0]
        name = data[at + 46 : at + 46 + name_len].decode()
        start = local + 30 + sum(struct.unpack("<HH", data[local + 26 : local + 30]))
        body = data[start : start + packed]
        if method not in (0, 8):
            raise SystemExit(f"{path}: {name} сжат способом {method}")
        files.append((name, zlib.decompress(body, -15) if method == 8 else body))
        at += 46 + name_len + extra + comment
    return files


def write_jar(path: Path, files: list[tuple[str, bytes]]) -> None:
    # Без сжатия: копия системы сжимается целиком.
    with zipfile.ZipFile(path, "w", zipfile.ZIP_STORED) as z:
        for name, body in files:
            z.writestr(zipfile.ZipInfo(name, DATE), body)


def brand_ftl(russian: bool) -> bytes:
    lines = []
    for term, value in TERMS.items():
        if russian and value == NAME:
            lines.append(f"{term} =\n    {{ $case ->")
            lines += [f"        [{case}] {word} AgOS" for case, word in CASES.items()]
            lines.append(f"       *[nominative] {NAME}\n    }}\n    .gender = masculine")
        else:
            lines.append(f"{term} = {value}")
    lines.append(f"trademarkInfo = {NOTICE}")
    return ("\n".join(lines) + "\n").encode()


def wordmark() -> bytes:
    return (
        '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 420 80">'
        '<text x="0" y="60" font-family="Inter" font-size="60" font-weight="600" fill="context-fill #f1f1f6">'
        f"{NAME}</text></svg>"
    ).encode()


def rebrand(name: str, body: bytes, icons: Path, russian: bool) -> bytes | None:
    """Новое содержимое файла. None: файл остаётся прежним."""
    folder, _, leaf = name.rpartition("/")
    if leaf == "brand.ftl":
        return brand_ftl(russian)
    if leaf == "brand.properties":
        return f"brandShorterName={NAME}\nbrandShortName={NAME}\nbrandFullName={NAME}\n".encode()
    if leaf == "brandings.ftl":
        return re.sub(rb"(?m)^(-(?:firefox|screenshots|translations|profiler)[\w-]* = )(.*?)Firefox", rb"\1\2AgOS", body)
    if not folder.endswith("content/branding"):
        return None
    if leaf.endswith("wordmark.svg"):
        return wordmark()
    if leaf == "about-logo.svg":
        return (icons / "icon.svg").read_bytes()
    if leaf.endswith((".png", ".ico")):
        size = re.search(r"\d+(?=\.png$)", leaf)
        pixels = 384 if "@2x" in leaf else int(size[0]) if size else 192
        return (icons / f"{pixels}.png").read_bytes()
    if leaf == "aboutDialog.css":
        return body.replace(b"#20123a", b"#07080d").replace(b"hsla(235, 43%, 10%, 0.5)", b"#0e0f15")
    return None


def patch(source: Path, target: Path, icons: Path, russian: bool = False) -> int:
    changed, files = 0, []
    for name, body in read_jar(source):
        if name.startswith("META-INF/"):
            continue
        new = rebrand(name, body, icons, russian)
        changed += new is not None and new != body
        files.append((name, body if new is None else new))
    write_jar(target, files)
    print(f"{target.name}: заменено файлов: {changed}")
    return changed


def main() -> None:
    root, langpack, icons = (Path(a) for a in sys.argv[1:4])
    app = root / "usr/lib/firefox-esr"
    if patch(app / "browser/omni.ja", app / "browser/omni.ja", icons) < 15:
        raise SystemExit("в omni.ja не нашлись имя и значки, проверьте build/browser.py")
    patch(app / "omni.ja", app / "omni.ja", icons)
    extensions = app / "browser/extensions"
    extensions.mkdir(exist_ok=True)
    if not patch(langpack, extensions / "langpack-ru@firefox.mozilla.org.xpi", icons, russian=True):
        raise SystemExit("в русском пакете не нашлось имя браузера")
    for png in (app / "browser/chrome/icons/default").glob("default*.png"):
        png.write_bytes((icons / f"{png.stem.removeprefix('default')}.png").read_bytes())


if __name__ == "__main__":
    main()
