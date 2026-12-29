#!/usr/bin/env python3
"""Ворота перед выпуском (ADR 0047). По образцу verify-release.sh из Gleam OS (MIT).

Исходники проверяются всегда. Права, службы и группы в собранном корне тоже,
если он есть; с --release без собранного корня ворота не пройдены.
"""

from __future__ import annotations

import argparse
import os
import re
import shutil
import stat
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
SKIP_DIRS = {".git", ".build", ".packages", "target", "out", "node_modules", "__pycache__"}
# Строка целиком: так выглядит настоящий ключ, а не упоминание о нём в тексте.
PRIVATE = re.compile(rb"^-----BEGIN ([A-Z]+ )*PRIVATE KEY-----\s*$", re.M)
SERVICES = ("agos-trust", "agos-broker", "agos-journal")
# Свои сценарии: их каталоги и расширения не угадать, поэтому смотрится первая строка.
SHELLS = {"sh": "sh", "ash": "sh", "openrc-run": "sh", "bash": "bash"}


def files(top: Path, skip=SKIP_DIRS):
    for folder, dirs, names in os.walk(top):
        dirs[:] = [d for d in dirs if d not in skip]
        for name in names:
            path = Path(folder) / name
            if path.is_file() and not path.is_symlink():
                yield path


def private_keys(top: Path) -> list[str]:
    found = [f"закрытый ключ: {p.relative_to(top)}" for p in files(top) if PRIVATE.search(p.read_bytes())]
    keys = top / "keys"
    if keys.is_dir():
        found += [f"в keys/ лишний файл: {p.name}" for p in sorted(keys.iterdir())
                  if p.name not in ("README.md", "agos-update.crt")]
    return found


def versions(top: Path) -> list[str]:
    image = (top / "build/image.sh").read_text(encoding="utf-8")
    line = re.search(r"^VERSION=(.*)$", image, re.M)
    number = line and line[1].split() and line[1].split()[-1]
    if not number or not re.fullmatch(r"\d+(\.\d+){0,3}", number):
        return ["в build/image.sh версия не читается: последнее слово VERSION должно быть числом"]
    found = []
    workflow = top / ".github/workflows/image.yml"
    if workflow.is_file():
        for other in sorted(set(re.findall(r"agos-image-(\d+(?:\.\d+)*)", workflow.read_text(encoding="utf-8")))):
            if other != number:
                found.append(f"образ называется {other}, а внутри версия {number}")
    manifest = top / "build/out/update/manifest"
    if manifest.is_file() and f"\nversion {number}\n" not in manifest.read_text(encoding="utf-8"):
        found.append(f"в манифесте обновления не версия {number}")
    return found


def scripts(top: Path) -> list[str]:
    if not shutil.which("shellcheck"):
        return ["нет shellcheck, сценарии не проверены (apt install shellcheck)"]
    found = []
    for path in files(top):
        with path.open("rb") as handle:
            first = handle.readline(200)
        words = first[2:].decode("ascii", "replace").split() if first.startswith(b"#!") else []
        if not words:
            continue
        name = Path(words[1] if words[0].endswith("/env") and len(words) > 1 else words[0]).name
        shell = SHELLS.get(name)
        if not shell:
            continue
        rel = path.relative_to(top)
        for command in ([shell, "-n", str(path)], ["shellcheck", "-S", "error", "-s", shell, str(path)]):
            run = subprocess.run(command, capture_output=True, text=True)
            if run.returncode:
                found.append(f"{command[0]}: {rel}: {(run.stdout + run.stderr).strip()}")
                break
    return found


def services(top: Path) -> list[str]:
    image = (top / "build/image.sh").read_text(encoding="utf-8")
    return [f"служба {name} не включена в build/image.sh" for name in SERVICES
            if not re.search(rf"^add_svc default {name}$", image, re.M)]


def input_group(top: Path) -> list[str]:
    """Группа input даёт читать все нажатия. Её не получает никто."""
    found = []
    for path in sorted((top / "build").glob("*.sh")):
        text = path.read_text(encoding="utf-8")
        for number, line in enumerate(text.splitlines(), 1):
            code = line.split("#", 1)[0]
            if re.search(r"(addgroup|adduser|usermod|gpasswd|for group in)\b.*\binput\b", code):
                found.append(f"группа input: build/{path.name}:{number}")
    return found


def image_root(root: Path) -> list[str]:
    found = []
    for line in (root / "etc/group").read_text(encoding="utf-8").splitlines():
        name, _, _, members = line.split(":")
        if name == "input" and members:
            found.append(f"в образе в группе input: {members}")
    found += [f"в образе не запускается служба {name}" for name in SERVICES
              if not (root / "etc/runlevels/default" / name).is_symlink()]
    # Что должно принадлежать root и закрыто от чужой записи. Секреты закрыты и от чтения.
    for rel, forbidden in (("etc/shadow", 0o027), ("etc/doas.d/agos.conf", 0o077),
                           ("etc/agos/update.conf", 0o022), ("usr/share/agos/agos-update.crt", 0o022)):
        path = root / rel
        if not os.path.lexists(path):
            if rel in ("etc/shadow", "etc/doas.d/agos.conf"):
                found.append(f"в образе нет {rel}")
            continue
        info = path.lstat()
        if not stat.S_ISREG(info.st_mode) or info.st_uid != 0 or stat.S_IMODE(info.st_mode) & forbidden:
            found.append(f"права {rel}: {stat.filemode(info.st_mode)}, владелец {info.st_uid}")
    for path in files(root, skip=()):
        if path.lstat().st_mode & 0o002:
            found.append(f"пишут все: {path.relative_to(root)}")
    for path in (p for folder in ("etc/agos", "usr/share/agos", "root", "home") for p in files(root / folder)):
        if PRIVATE.search(path.read_bytes()):
            found.append(f"закрытый ключ в образе: {path.relative_to(root)}")
    return found


def verify(top: Path, root: Path, release: bool) -> list[str]:
    found = []
    for check in (private_keys, versions, scripts, services, input_group):
        found += check(top)
    if (root / "etc/group").is_file():
        found += image_root(root)
    elif release:
        found.append(f"нет собранного образа в {root}: сначала make image")
    return found


def main() -> None:
    args = argparse.ArgumentParser()
    args.add_argument("--release", action="store_true")
    release = args.parse_args().release
    root = ROOT / ".build/alpine/work/rootfs"
    found = verify(ROOT, root, release)
    for line in found:
        print(f"verify-invariants: {line}", file=sys.stderr)
    if found:
        sys.exit(1)
    built = "исходники и собранный образ" if (root / "etc/group").is_file() else "только исходники, образ не собран"
    print(f"verify-invariants: всё на месте ({built})")


if __name__ == "__main__":
    main()
