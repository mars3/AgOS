#!/usr/bin/env python3
"""Сборка: пакеты берутся по блокировке, удаление .build не трогает репозиторий.

Сеть и Alpine не нужны. Проверки с mount требуют root, иначе пропускаются.
"""

from __future__ import annotations

import functools
import hashlib
import http.server
import os
import shutil
import subprocess
import sys
import tempfile
import threading
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "build"))
sys.dont_write_bytecode = True
import packages  # noqa: E402


class Quiet(http.server.SimpleHTTPRequestHandler):
    def log_message(self, *args: object) -> None:
        pass


class Packages(unittest.TestCase):
    def setUp(self) -> None:
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.dir = Path(tmp.name)
        for repo in ("main", "community"):
            (self.dir / "srv" / repo / "x86_64").mkdir(parents=True)
        server = http.server.ThreadingHTTPServer(
            ("127.0.0.1", 0), functools.partial(Quiet, directory=str(self.dir / "srv"))
        )
        threading.Thread(target=server.serve_forever, daemon=True).start()
        self.addCleanup(server.server_close)
        self.addCleanup(server.shutdown)
        base = f"http://127.0.0.1:{server.server_port}"
        self.repos = self.dir / "repositories"
        self.repos.write_text(f"{base}/main\n{base}/community\n")
        self.lock = self.dir / "packages.lock"
        self.store = self.dir / "store"
        self.cache = self.dir / "cache"
        self.cache.mkdir()

    def publish(self, repo: str, name: str, data: bytes) -> Path:
        path = self.dir / "srv" / repo / "x86_64" / name
        path.write_bytes(data)
        return path

    def write_lock(self, *rows: tuple[str, str, bytes]) -> None:
        self.lock.write_text(
            "# заголовок\n" + "".join(f"{n} {v} {hashlib.sha256(d).hexdigest()}\n" for n, v, d in rows)
        )

    def fetch(self) -> int:
        return packages.fetch(self.lock, self.repos, self.store, self.cache)

    def rootfs(self, *pkgs: tuple[str, str]) -> Path:
        db = self.dir / "rootfs/lib/apk/db"
        db.mkdir(parents=True, exist_ok=True)
        (db / "installed").write_text("".join(f"C:Q1x\nP:{n}\nV:{v}\n\n" for n, v in pkgs))
        return self.dir / "rootfs"

    def test_both_repositories(self) -> None:
        self.publish("main", "a-1-r0.apk", b"a")
        self.publish("community", "b-2-r0.apk", b"b")
        self.write_lock(("a", "1-r0", b"a"), ("b", "2-r0", b"b"))
        self.assertEqual(self.fetch(), 2)
        self.assertEqual((self.store / "b-2-r0.apk").read_bytes(), b"b")

    def test_newer_version_in_alpine_does_not_break_the_build(self) -> None:
        old = self.publish("main", "a-1-r0.apk", b"a")
        self.write_lock(("a", "1-r0", b"a"))
        self.fetch()
        old.unlink()
        self.publish("main", "a-2-r0.apk", b"new")
        self.assertEqual(self.fetch(), 1)
        self.assertEqual([p.name for p in self.store.iterdir()], ["a-1-r0.apk"])

    def test_missing_version_is_named(self) -> None:
        self.publish("main", "a-2-r0.apk", b"new")
        self.write_lock(("a", "1-r0", b"a"))
        with self.assertRaisesRegex(packages.PackageError, "a 1-r0.*больше нет(.|\n)*make lock"):
            self.fetch()

    def test_changed_file_is_rejected(self) -> None:
        self.publish("main", "a-1-r0.apk", b"evil")
        self.write_lock(("a", "1-r0", b"a"))
        with self.assertRaisesRegex(packages.PackageError, "sha256"):
            self.fetch()
        self.assertEqual(list(self.store.iterdir()), [])

    def test_damaged_store_is_repaired(self) -> None:
        self.publish("main", "a-1-r0.apk", b"a")
        self.write_lock(("a", "1-r0", b"a"))
        self.store.mkdir()
        (self.store / "a-1-r0.apk").write_bytes(b"half")
        self.fetch()
        self.assertEqual((self.store / "a-1-r0.apk").read_bytes(), b"a")

    def test_old_apk_cache_is_reused(self) -> None:
        (self.cache / "a-1-r0.1234abcd.apk").write_bytes(b"a")
        self.write_lock(("a", "1-r0", b"a"))
        self.assertEqual(self.fetch(), 1)

    def test_check(self) -> None:
        self.write_lock(("a", "1-r0", b"a"), ("b", "2-r0", b"b"))
        self.assertEqual(packages.check(self.lock, self.rootfs(("a", "1-r0"), ("b", "2-r0"))), 2)
        with self.assertRaisesRegex(packages.PackageError, "лишний: b 3-r0(.|\n)*не встал: b 2-r0"):
            packages.check(self.lock, self.rootfs(("a", "1-r0"), ("b", "3-r0")))

    def test_new_lock_can_be_fetched(self) -> None:
        self.publish("main", "a-2-r0.apk", b"new")
        (self.cache / "b-2-r0.99.apk").write_bytes(b"b")
        rootfs = self.rootfs(("b", "2-r0"), ("a", "2-r0"))
        self.assertEqual(packages.write_lock(self.lock, rootfs, self.repos, self.store, self.cache), 2)
        self.assertEqual([r[:2] for r in packages.read_lock(self.lock)], [("a", "2-r0"), ("b", "2-r0")])
        self.assertEqual(self.fetch(), 2)

    def test_real_lock_is_readable(self) -> None:
        rows = packages.read_lock(ROOT / "packages.lock")
        names = [r[0] for r in rows]
        self.assertEqual(len(names), len(set(names)))
        packages.covers(ROOT / "packages.lock", ROOT / "build/world")


@unittest.skipUnless(os.geteuid() == 0, "нужен root")
class Clean(unittest.TestCase):
    def setUp(self) -> None:
        # Пробел в пути: mountinfo его экранирует.
        self.repo = Path(tempfile.mkdtemp(prefix="agos clean "))
        self.addCleanup(self.remove)
        shutil.copytree(ROOT / "build", self.repo / "build", ignore=shutil.ignore_patterns("out"))
        (self.repo / "README.md").write_text("цел")
        (self.repo / ".packages").mkdir()
        self.work = self.repo / ".build/alpine/work"
        self.work.mkdir(parents=True)

    def remove(self) -> None:
        if self.repo.exists():
            subprocess.run([self.repo / "build/clean.sh"], check=True, capture_output=True)
            shutil.rmtree(self.repo)

    def mount(self) -> None:
        if subprocess.run(["mount", "--bind", self.repo, self.work], capture_output=True).returncode:
            self.skipTest("mount здесь запрещён")

    def test_clean_with_mount_left_by_old_build(self) -> None:
        self.mount()
        subprocess.run([self.repo / "build/clean.sh"], check=True)
        self.assertFalse((self.repo / ".build").exists())
        self.assertEqual((self.repo / "README.md").read_text(), "цел")
        self.assertTrue((self.repo / "build/image.sh").is_file())
        self.assertTrue((self.repo / ".packages").is_dir())

    def test_busy_mount_stops_clean(self) -> None:
        self.mount()
        holder = subprocess.Popen(["sleep", "60"], cwd=self.work)
        try:
            done = subprocess.run([self.repo / "build/clean.sh"], capture_output=True, text=True)
        finally:
            holder.kill()
            holder.wait()
        self.assertNotEqual(done.returncode, 0)
        self.assertEqual((self.repo / "README.md").read_text(), "цел")

    def test_commands_in_tool_root_leave_no_mounts(self) -> None:
        self.mount()
        subprocess.run([self.repo / "build/clean.sh"], check=True)
        tool = self.repo / ".build/alpine"
        for name in ("proc", "dev", "bin"):
            (tool / name).mkdir(parents=True)
        (tool / "probe").write_text("цел")
        script = f"""
            AGOS_ROOT='{self.repo}'; TOOL='{tool}'; . '{self.repo}/build/common.sh'
            in_tool /bin/нет-такой-команды; mounts_under "$AGOS_ROOT"
        """
        done = subprocess.run(["bash", "-c", script], capture_output=True, text=True)
        self.assertIn("chroot", done.stderr)
        self.assertEqual(done.stdout, "")


class Speaker(unittest.TestCase):
    def test_chosen_output_wins_while_it_is_there(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            Path(tmp, "pcm").write_text("00-03: HDMI 0 : HDMI 0 : playback 1\n01-00: ALC : ALC : playback 1\n")
            for card, name in (("card0", "NVidia"), ("card1", "PCH")):
                Path(tmp, card).mkdir()
                Path(tmp, card, "id").write_text(name + "\n")
            conf = Path(tmp, "system.conf")

            def pick() -> str:
                env = {"AGOS_PCM": tmp, "AGOS_CONF": str(conf), "PATH": os.environ["PATH"]}
                return subprocess.run([ROOT / "apps/player/agos-speaker"], env=env, capture_output=True, text=True).stdout.strip()

            self.assertEqual(pick(), "1")
            conf.write_text("output=NVidia\n")
            self.assertEqual(pick(), "0")
            conf.write_text("output=Device\n")
            self.assertEqual(pick(), "1")


class Microphone(unittest.TestCase):
    def pick(self, pcm: str, usb: str = "") -> str:
        with tempfile.TemporaryDirectory() as tmp:
            Path(tmp, "pcm").write_text(pcm)
            if usb:
                Path(tmp, usb).mkdir()
                Path(tmp, usb, "usbid").touch()
            run = subprocess.run([ROOT / "build/files/agos-mic"], env={"AGOS_PCM": tmp}, capture_output=True, text=True)
            return run.stdout.strip()

    def test_best_microphone(self) -> None:
        hdmi = "00-03: HDMI 0 : HDMI 0 : playback 1\n"
        analog = "01-00: ALC Analog : ALC Analog : playback 1 : capture 1\n"
        dmic = "01-06: DMIC (*) :  : capture 1\n"
        usb = "02-00: USB Audio : USB Audio : capture 1\n"
        self.assertEqual(self.pick(hdmi), "")
        self.assertEqual(self.pick(hdmi + analog), "1,0")
        self.assertEqual(self.pick(hdmi + analog + dmic), "1,6")
        self.assertEqual(self.pick(analog + dmic + usb, "card2"), "2,0")


if __name__ == "__main__":
    unittest.main()
