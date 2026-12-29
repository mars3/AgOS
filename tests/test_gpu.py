#!/usr/bin/env python3
"""Выбор драйвера NVIDIA (gpu/agos-gpu) на поддельном /sys. Сеть и root не нужны."""

from __future__ import annotations

import os
import subprocess
import tempfile
import unittest
from pathlib import Path

SCRIPT = Path(__file__).resolve().parents[1] / "gpu/agos-gpu"
# Подставные команды записывают вызовы. modprobe, названный в $BROKEN, не срабатывает.
FAKE = """#!/bin/sh
echo "$(basename "$0") $*" >> "$CALLS"
[ "$(basename "$0")" != modprobe ] || [ "$1" != "$BROKEN" ]
"""


class Gpu(unittest.TestCase):
    def setUp(self) -> None:
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        self.bin = self.root / "bin"
        self.bin.mkdir()
        for name in ("modprobe", "rmmod", "mount", "mknod", "chgrp", "chmod", "logger", "sync", "sleep"):
            (self.bin / name).write_text(FAKE)
            (self.bin / name).chmod(0o755)
        for d in ("dev", "proc", "usr/lib/nvidia", "run/user/1000"):
            (self.root / d).mkdir(parents=True)
        (self.root / "proc/cmdline").write_text("agos.slot=a\n")
        (self.root / "proc/devices").write_text("195 nvidia\n511 nvidia-uvm\n")
        (self.root / "usr/lib/nvidia/version").write_text("580.1\n")

    def card(self, slot: str, vendor: str, device: str, screen: str | None) -> None:
        dev = self.root / "sys/bus/pci/devices" / slot
        dev.mkdir(parents=True)
        (dev / "class").write_text("0x030000\n")
        (dev / "vendor").write_text(vendor + "\n")
        (dev / "device").write_text(device + "\n")
        if screen:
            (dev / "drm" / screen).mkdir(parents=True)
            (dev / "drm" / f"{screen}-eDP-1").mkdir()

    def run_it(self, what: str = "start", broken: str = "-") -> tuple[str, list[str]]:
        calls = self.root / "calls"
        calls.write_text("")
        env = {"PATH": f"{self.bin}:{os.environ['PATH']}", "AGOS_GPU_ROOT": str(self.root), "CALLS": str(calls), "BROKEN": broken}
        subprocess.run(["sh", str(SCRIPT), what], env=env, check=True, capture_output=True)
        note = self.root / "run/agos/gpu"
        return note.read_text() if note.exists() else "", calls.read_text().splitlines()

    def read(self, path: str) -> str:
        file = self.root / path
        return file.read_text() if file.exists() else ""

    def test_without_nvidia_nothing_happens(self) -> None:
        self.card("0000:00:02.0", "0x8086", "0x591b", "card0")
        self.assertEqual(self.run_it(), ("", []))

    def test_single_card_draws_the_screen(self) -> None:
        self.card("0000:01:00.0", "0x10de", "0x1c8d", "card0")
        note, calls = self.run_it()
        self.assertIn("он же рисует экран", note)
        self.assertTrue(self.read("run/agos/ld.path").startswith("/usr/lib/nvidia/gl:/usr/lib/nvidia:/lib:"))
        self.assertIn("__GLX_VENDOR_LIBRARY_NAME=nvidia", self.read("run/agos/gpu.env"))
        self.assertIn(f"mknod {self.root}/dev/nvidia0 c 195 0", calls)
        self.assertIn(f"mknod {self.root}/dev/nvidia-uvm c 511 0", calls)
        self.assertNotIn("modprobe nouveau", calls)

    def test_intel_draws_when_present(self) -> None:
        self.card("0000:00:02.0", "0x8086", "0x591b", "card1")
        self.card("0000:01:00.0", "0x10de", "0x1c8d", "card0")
        note, _ = self.run_it()
        self.assertIn("экран рисует встроенная карта", note)
        self.assertNotIn("/gl", self.read("run/agos/ld.path"))
        self.assertIn("AQ_DRM_DEVICES=/dev/dri/card1", self.read("run/agos/gpu.env"))

    def test_broken_driver_falls_back(self) -> None:
        self.card("0000:01:00.0", "0x10de", "0x1c8d", "card0")
        note, calls = self.run_it(broken="nvidia-drm")
        self.assertIn("не загрузился", note)
        self.assertEqual(calls[-2:], ["modprobe nouveau", f"logger -t agos-gpu {note.strip()}"])
        self.assertEqual(self.read("run/agos/ld.path"), "")

    def test_no_screen_node_falls_back(self) -> None:
        self.card("0000:01:00.0", "0x10de", "0x1c8d", None)
        self.assertIn("не загрузился", self.run_it()[0])

    def test_two_hangs_then_nouveau_forever(self) -> None:
        self.card("0000:01:00.0", "0x10de", "0x1c8d", "card0")
        for _ in range(2):
            self.assertIn("Закрытый", self.run_it()[0])
            self.assertIn("в прошлый раз не дошёл", self.run_it()[0])
        self.assertIn("не заработал", self.run_it()[0])
        # Новая версия драйвера получает новую попытку.
        (self.root / "usr/lib/nvidia/version").write_text("580.2\n")
        self.assertIn("Закрытый драйвер NVIDIA 580.2", self.run_it()[0])

    def test_good_boot_clears_the_counter(self) -> None:
        self.card("0000:01:00.0", "0x10de", "0x1c8d", "card0")
        for _ in range(5):
            self.assertIn("он же рисует", self.run_it()[0])
            self.run_it("ok")

    def test_screen_without_gpu_means_nouveau_next_time(self) -> None:
        self.card("0000:01:00.0", "0x10de", "0x1c8d", "card0")
        self.run_it()
        (self.root / "run/user/1000/no-gpu").touch()
        self.run_it("ok")
        self.assertIn("не заработал", self.run_it()[0])

    def test_other_cards_and_safe_mode_use_nouveau(self) -> None:
        self.card("0000:01:00.0", "0x10de", "0x2520", "card0")
        self.assertIn("не подходит", self.run_it()[0])
        (self.root / "proc/cmdline").write_text("agos.safe=1\n")
        self.assertIn("безопасный режим", self.run_it()[0])


if __name__ == "__main__":
    unittest.main()
