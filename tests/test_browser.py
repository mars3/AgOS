#!/usr/bin/env python3
"""Быстрые сверки браузера: цвета, политики, версия перевода."""

import json
import re
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
style = (ROOT / "style/agos.css").read_text(encoding="utf-8")
colors = set(re.findall(r"#[0-9a-f]{6}\b", style))
names = set(re.findall(r"(--agos-[a-z-]+):", style))

for name in ("browser/gtk-3.0/gtk.css", "browser/agos.js", "browser/icon.svg", "browser/dark/page.js", "browser/dark/on.svg", "browser/dark/off.svg"):
    extra = set(re.findall(r"#[0-9a-fA-F]{6}\b", (ROOT / name).read_text(encoding="utf-8"))) - colors
    assert not extra, f"{name}: цветов {sorted(extra)} нет в style/agos.css"
for path in (ROOT / "browser").glob("[cd]*/*.css"):
    text = path.read_text(encoding="utf-8")
    assert not re.search(r"#[0-9a-fA-F]{6}\b", text), f"{path.name}: цвет числом, а не именем из style/agos.css"
    extra = set(re.findall(r"var\((--agos-[a-z-]+)", text)) - names
    assert not extra, f"{path.name}: {sorted(extra)} нет в style/agos.css"

policies = json.loads((ROOT / "browser/policies.json").read_text(encoding="utf-8"))["policies"]
assert policies["DisableTelemetry"] and policies["DisableAppUpdate"]

version = re.search(r"^VERSION=(.+)$", (ROOT / "browser/fetch.sh").read_text(encoding="utf-8"), re.M)[1]
locked = re.search(r"^firefox-esr (\S+)-r\d+ ", (ROOT / "packages.lock").read_text(encoding="utf-8"), re.M)
assert locked and locked[1] == version, f"перевод для {version}, пакет {locked and locked[1]}"
print("browser: хорошо")
