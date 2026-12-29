#!/usr/bin/env python3
"""Маленький корень для быстрых проверок: только службы, пользователи и пустые каталоги.

Нужен, когда полного образа нет. Службы собираются на этой машине статически под musl,
поэтому ни Alpine, ни Docker, ни сеть для пакетов не нужны. Ядро, экран и модель
сюда не входят: их проверяют m2-check и остальные.
"""

from __future__ import annotations

import os
import shutil
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
TARGET = "x86_64-unknown-linux-musl"
BUILD = ROOT / ".build/overlay"
SERVICES = ("agos-journal", "agos-tools", "agos-broker", "agos-agent")
BINARIES = {"control": ("agos-journal", "agos-broker", "agos-tools", "agos-log"), "agent": ("agos-agent", "agos")}
# Как в build/image.sh, build/control.sh и build/ai.sh. Что в образе те же пользователи,
# проверяет запуск с настоящим корнем после make image.
USERS = (("agos", 1000), ("agos-journal", 101), ("agos-broker", 102), ("agos-trust", 103), ("agos-tools", 104), ("agos-agent", 105))


def build() -> Path:
    for crate, names in BINARIES.items():
        command = ["cargo", "build", "--release", "--locked", "--target", TARGET, "--manifest-path", str(ROOT / crate / "Cargo.toml")]
        command += [part for name in names for part in ("--bin", name)]
        subprocess.run(command, check=True, env=os.environ | {"CARGO_TARGET_DIR": str(BUILD / "target")})
    return BUILD / "target" / TARGET / "release"


def assemble(built: Path) -> Path:
    root = BUILD / "root"
    shutil.rmtree(root, ignore_errors=True)
    for folder in ("etc/init.d", "usr/libexec", "usr/bin", "usr/share/agos", "usr/share/applications", "proc", "dev", "run", "tmp", "var/agos", "home/agos"):
        (root / folder).mkdir(parents=True, exist_ok=True)
    for name in ("agos-journal", "agos-broker", "agos-tools", "agos-agent"):
        shutil.copy(built / name, root / "usr/libexec" / name)
    for name in ("agos-log", "agos"):
        shutil.copy(built / name, root / "usr/bin" / name)
    for name in SERVICES:
        source = ROOT / ("agent" if name == "agos-agent" else "control") / "openrc" / name
        shutil.copy(source, root / "etc/init.d" / name)
    shutil.copytree(ROOT / "agent/skills", root / "usr/share/agos/skills")
    users = [("root", 0), *USERS]
    (root / "etc/passwd").write_text("".join(f"{n}:x:{i}:{i}::/home/{n}:/sbin/nologin\n" for n, i in users))
    groups = [*users, ("audio", 18), ("nogroup", 65533)]
    (root / "etc/group").write_text("".join(f"{n}:x:{i}:\n" for n, i in groups))
    os.chown(root / "home/agos", 1000, 1000)
    (root / "home/agos").chmod(0o755)
    (root / "tmp").chmod(0o1777)
    return root


if __name__ == "__main__":
    if os.geteuid() != 0:
        sys.exit("overlay: нужен root")
    print(assemble(build()))
