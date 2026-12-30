#!/usr/bin/env python3
"""Ворота должны не пропускать то, ради чего поставлены: каждое нарушение подкладывается."""

from __future__ import annotations

import os
import tempfile
import unittest
from pathlib import Path

import verify_invariants as gate

IMAGE = """VERSION=пробная 0.7
for group in seat video; do
add_svc default agos-trust
add_svc default agos-broker
add_svc default agos-journal
"""


class Gate(unittest.TestCase):
    def setUp(self) -> None:
        self.dir = tempfile.TemporaryDirectory()
        self.top = Path(self.dir.name)
        self.write("build/image.sh", IMAGE)

    def tearDown(self) -> None:
        self.dir.cleanup()

    def write(self, rel: str, text: str, mode: int = 0o644) -> Path:
        path = self.top / rel
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text, encoding="utf-8")
        path.chmod(mode)
        return path

    def test_private_key_and_stray_file_in_keys(self) -> None:
        self.assertEqual(gate.private_keys(self.top), [])
        self.write("docs/a.md", "Блоков `BEGIN PRIVATE KEY` в дереве нет.")
        self.assertEqual(gate.private_keys(self.top), [])
        # Склеено, чтобы сами ворота не приняли этот файл за ключ.
        self.write("x/anything.txt", "-----BEGIN " + "PRIVATE KEY-----\nAAAA\n")
        self.write("keys/agos.key", "")
        self.assertEqual(len(gate.private_keys(self.top)), 2)

    def test_version(self) -> None:
        self.assertEqual(gate.versions(self.top), [])
        self.write(".github/workflows/image.yml", "name: agos-image-0.6\n")
        self.assertEqual(len(gate.versions(self.top)), 1)
        self.write("build/image.sh", "VERSION=пробная\n")
        self.assertEqual(len(gate.versions(self.top)), 1)

    def test_broken_script(self) -> None:
        self.write("a/ok", "#!/bin/sh\necho ok\n")
        self.assertEqual(gate.scripts(self.top), [])
        self.write("a/broken", "#!/sbin/openrc-run\nif true; then\n")
        self.assertEqual(len(gate.scripts(self.top)), 1)

    def test_service_missing(self) -> None:
        self.write("build/image.sh", IMAGE.replace("add_svc default agos-trust", "# agos-trust"))
        self.assertEqual(len(gate.services(self.top)), 1)

    def test_input_group(self) -> None:
        self.assertEqual(gate.input_group(self.top), [])
        for line in ("for group in seat video input; do", 'chroot "$ROOTFS" /usr/sbin/addgroup agos input',
                     "adduser -S -G input agos-agent"):
            self.write("build/image.sh", line + "\n")
            self.assertEqual(len(gate.input_group(self.top)), 1, line)

    @unittest.skipUnless(os.geteuid() == 0, "владельца root проверить без root нечем")
    def test_image_root(self) -> None:
        self.write("r/etc/group", "input:x:97:\nagos:x:1000:\n")
        self.write("r/etc/shadow", "root:!::\n", 0o640)
        self.write("r/etc/doas.d/agos.conf", "", 0o600)
        level = self.top / "r/etc/runlevels/default"
        level.mkdir(parents=True)
        for name in gate.SERVICES:
            (level / name).symlink_to("/etc/init.d/" + name)
        self.assertEqual(gate.image_root(self.top / "r"), [])
        self.write("r/etc/group", "input:x:97:agos\n")
        (self.top / "r/etc/shadow").chmod(0o644)
        self.write("r/etc/agos/update.conf", "source=/x\n", 0o666)
        (level / "agos-journal").unlink()
        # group, служба, shadow, update.conf дважды: права и «пишут все».
        self.assertEqual(len(gate.image_root(self.top / "r")), 5)

    def test_release_needs_a_built_image(self) -> None:
        self.assertTrue(any("make image" in s for s in gate.verify(self.top, self.top / "none", True)))


if __name__ == "__main__":
    unittest.main()
