#!/usr/bin/env python3
"""Пакет обновления из собранного образа (ADR 0048). Ключей не создаёт и не читает.

`make bundle` кладёт в build/out/update манифест, копию системы, ядро и
initramfs. Подписывает человек на своей машине, `make sign` проверяет подпись.
"""

from __future__ import annotations

import argparse
import hashlib
import re
import shutil
import struct
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
SECTOR = 512
NAMES = ("system.squashfs", "vmlinuz-lts", "initramfs-lts")


def fail(message: str) -> None:
    print(f"bundle: {message}", file=sys.stderr)
    sys.exit(1)


def slot_start(image: Path, label: str) -> int:
    """Начало раздела в байтах по таблице GPT."""
    with image.open("rb") as disk:
        disk.seek(SECTOR)
        header = disk.read(92)
        if header[:8] != b"EFI PART":
            fail(f"в {image} нет таблицы GPT")
        first, count, size = struct.unpack_from("<QII", header, 72)
        disk.seek(first * SECTOR)
        for _ in range(count):
            entry = disk.read(size)
            if entry[56:128].decode("utf-16-le").rstrip("\0") == label:
                return struct.unpack_from("<Q", entry, 32)[0] * SECTOR
    fail(f"в {image} нет раздела {label}")


def copy_system(image: Path, target: Path) -> None:
    """Копия системы без пустого хвоста раздела: длину знает сам squashfs."""
    with image.open("rb") as disk, target.open("wb") as out:
        start = slot_start(image, "agos-a")
        disk.seek(start)
        head = disk.read(48)
        if head[:4] != b"hsqs":
            fail("в разделе agos-a нет squashfs")
        used = struct.unpack_from("<Q", head, 40)[0]
        left = (used + 4095) // 4096 * 4096
        disk.seek(start)
        while left:
            block = disk.read(min(left, 1 << 20))
            if not block:
                fail("образ обрезан")
            out.write(block)
            left -= len(block)


def manifest(package: Path, version: str) -> str:
    text = f"agos-update 1\nversion {version}\n"
    for name in NAMES:
        with (package / name).open("rb") as handle:
            digest = hashlib.file_digest(handle, "sha256").hexdigest()
        text += f"file {digest} {(package / name).stat().st_size} {name}\n"
    return text


def bundle(image: Path, boot: Path, version: str, package: Path) -> None:
    shutil.rmtree(package, ignore_errors=True)
    package.mkdir(parents=True)
    copy_system(image, package / "system.squashfs")
    for name in NAMES[1:]:
        shutil.copyfile(boot / name, package / name)
    (package / "manifest").write_text(manifest(package, version), encoding="utf-8")


def image_version() -> str:
    line = re.search(r"^VERSION=(.*)$", (ROOT / "build/image.sh").read_text(encoding="utf-8"), re.M)
    return line[1].split()[-1]


def sign(package: Path, anchor: Path) -> None:
    text = package / "manifest"
    signature = package / "manifest.sig"
    if not text.is_file():
        fail("пакета ещё нет: сначала make bundle")
    if not signature.is_file():
        print("Подпишите на своей машине, где лежит ключ (в репозиторий его не класть):")
        print(f"  openssl cms -sign -binary -in {text} -signer agos-update.crt \\")
        print(f"    -inkey agos-update.key -outform DER -out {signature}")
        print("Потом повторите make sign: он проверит подпись.")
        sys.exit(2)
    if not anchor.is_file():
        fail("нет keys/agos-update.crt, проверять подпись нечем")
    run = subprocess.run(
        ["openssl", "cms", "-verify", "-binary", "-inform", "DER", "-in", signature, "-content", text,
         "-nointern", "-certfile", anchor, "-CAfile", anchor, "-no-CApath", "-no-CAstore", "-purpose", "any",
         "-out", "/dev/null"],
        capture_output=True,
    )
    if run.returncode:
        fail("подпись не сходится с keys/agos-update.crt")
    print(f"Пакет подписан: {package}")


def main() -> None:
    args = argparse.ArgumentParser()
    args.add_argument("--sign", action="store_true")
    package = ROOT / "build/out/update"
    if args.parse_args().sign:
        sign(package, ROOT / "keys/agos-update.crt")
        return
    image = ROOT / "build/out/agos.img"
    boot = ROOT / ".build/alpine/work/rootfs/boot"
    if not image.is_file() or not boot.is_dir():
        fail("нет собранного образа: сначала make image")
    bundle(image, boot, image_version(), package)
    print(f"Пакет без подписи: {package}")


if __name__ == "__main__":
    main()
