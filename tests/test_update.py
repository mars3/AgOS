#!/usr/bin/env python3
"""Пакет из make bundle принимает agos-update, и миграции останавливаются на ошибке."""

from __future__ import annotations

import os
import shutil
import struct
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "build"))
import bundle  # noqa: E402


class Update(unittest.TestCase):
    def setUp(self) -> None:
        self.dir = tempfile.TemporaryDirectory()
        self.top = Path(self.dir.name)

    def tearDown(self) -> None:
        self.dir.cleanup()

    @unittest.skipUnless(shutil.which("sfdisk"), "нужен sfdisk")
    def test_bundle_takes_the_system_without_the_empty_tail(self) -> None:
        image = self.top / "agos.img"
        with image.open("wb") as handle:
            handle.truncate(8 << 20)
        subprocess.run(["sfdisk", "-q", image], check=True, text=True,
                       input='label: gpt\nsize=1MiB, name="esp"\nsize=2MiB, name="agos-a"\n')
        system = bytearray(os.urandom(5000))
        system[:4] = b"hsqs"
        struct.pack_into("<Q", system, 40, len(system))
        with image.open("r+b") as handle:
            handle.seek(bundle.slot_start(image, "agos-a"))
            handle.write(system)
        tree = self.top / "esp-tree"
        for name, source in bundle.UKIS.items():
            (tree / source).parent.mkdir(parents=True, exist_ok=True)
            (tree / source).write_text(name)
        package = self.top / "update"
        bundle.bundle(image, tree, "0.8", package)
        self.assertEqual((package / "system.squashfs").read_bytes(), bytes(system) + bytes(8192 - 5000))
        lines = (package / "manifest").read_text().splitlines()
        self.assertEqual(lines[:2], ["agos-update 1", "version 0.8"])
        self.assertEqual([line.split()[2:] for line in lines[2:]],
                         [["8192", "system.squashfs"], *[[str(len(name)), name] for name in bundle.UKIS]])

    def test_migrations_run_once_in_order_and_stop_on_error(self) -> None:
        scripts, done, log = self.top / "m", self.top / "done", self.top / "log"
        scripts.mkdir()
        (scripts / "0001-a").write_text(f"echo a >> {log}\n")
        (scripts / "0002-b").write_text("exit 1\n")
        (scripts / "0003-c").write_text(f"echo c >> {log}\n")
        run = [str(ROOT / "build/files/agos-migrate-run"), str(scripts), str(done)]
        self.assertEqual(subprocess.run(run, capture_output=True).returncode, 1)
        (scripts / "0002-b").write_text(f"echo b >> {log}\n")
        self.assertEqual(subprocess.run(run).returncode, 0)
        self.assertEqual(subprocess.run(run).returncode, 0)
        self.assertEqual(log.read_text().split(), ["a", "b", "c"])


if __name__ == "__main__":
    unittest.main()
