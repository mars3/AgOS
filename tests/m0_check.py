#!/usr/bin/env python3
"""Проверка вехи M0: решения записаны, закрытого ключа в дереве нет."""

from __future__ import annotations

import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]

REQUIRED = [
    "README.md",
    "Makefile",
    "docs/adr/README.md",
    "docs/adr/0001-alpine-base.md",
    "docs/adr/0002-bootloader.md",
    "docs/adr/0003-rootfs-format.md",
    "docs/adr/0004-mutable-dirs.md",
    "docs/adr/0005-data-partition.md",
    "docs/adr/0006-update-mechanism.md",
    "docs/adr/0007-compositor.md",
    "docs/adr/0008-language.md",
    "docs/adr/0009-signing.md",
    "docs/adr/0010-shell-and-prototype.md",
    "docs/adr/0011-m1-image.md",
    "docs/adr/0012-m2-slots.md",
    "docs/adr/0013-m3-boot-counter.md",
    "docs/architecture.md",
    "docs/threat-model.md",
    "docs/secure-boot.md",
    "docs/open-questions.md",
    "keys/README.md",
]

PHRASES = {
    "docs/adr/0001-alpine-base.md": "3.25.1",
    "docs/adr/0002-bootloader.md": "systemd-boot",
    "docs/adr/0003-rootfs-format.md": "squashfs",
    "docs/adr/0004-mutable-dirs.md": "overlayfs",
    "docs/adr/0005-data-partition.md": "LUKS2",
    "docs/adr/0006-update-mechanism.md": "agos-update",
    "docs/adr/0007-compositor.md": "labwc",
    "docs/adr/0008-language.md": "Rust",
    "docs/adr/0009-signing.md": "BEGIN PRIVATE KEY",
    "docs/adr/0010-shell-and-prototype.md": "prototype/",
    "docs/adr/0012-m2-slots.md": "LUKS2",
    "docs/adr/0013-m3-boot-counter.md": "UKI",
}

PRIVATE_MARKERS = (
    "-----BEGIN PRIVATE KEY-----",
    "-----BEGIN RSA PRIVATE KEY-----",
    "-----BEGIN EC PRIVATE KEY-----",
    "-----BEGIN OPENSSH PRIVATE KEY-----",
    "-----BEGIN ENCRYPTED PRIVATE KEY-----",
)

SKIP_NAMES = {
    "m0_check.py",
}


def fail(message: str) -> None:
    print(f"m0-check: {message}", file=sys.stderr)
    sys.exit(1)


def main() -> None:
    for rel in REQUIRED:
        path = ROOT / rel
        if not path.is_file():
            fail(f"нет файла {rel}")
        text = path.read_text(encoding="utf-8")
        if rel.startswith("docs/adr/00") and "Статус: принято" not in text:
            fail(f"{rel} без статуса решения")
        phrase = PHRASES.get(rel)
        if phrase and phrase not in text:
            fail(f"{rel} не содержит «{phrase}»")

    for path in ROOT.rglob("*"):
        if not path.is_file():
            continue
        if ".build" in path.parts or (path.parts and "out" in path.parts):
            continue
        if path.name in SKIP_NAMES:
            continue
        if path.stat().st_size > 1_000_000:
            continue
        if path.suffix in {".key", ".pem"} and "PRIVATE" in path.read_text(encoding="utf-8", errors="ignore"):
            fail(f"похож на закрытый ключ: {path.relative_to(ROOT)}")
        if path.name in {"id_rsa", "id_ed25519", "id_ecdsa"}:
            fail(f"закрытый ключ: {path.relative_to(ROOT)}")
        try:
            text = path.read_text(encoding="utf-8")
        except UnicodeDecodeError:
            continue
        for marker in PRIVATE_MARKERS:
            if marker in text:
                fail(f"{path.relative_to(ROOT)} содержит «{marker}»")

    readme = (ROOT / "README.md").read_text(encoding="utf-8")
    if "make m0-check" not in readme:
        fail("README не говорит, как проверить веху")
    if "M1" not in readme:
        fail("README не говорит, что дальше")
    print("m0-check: хорошо, веха M0 на месте, закрытых ключей нет")


if __name__ == "__main__":
    main()
