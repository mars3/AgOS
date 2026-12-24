#!/usr/bin/env python3
"""Образ грузится как USB-флешка и не меняет другой диск в том же ПК."""

from __future__ import annotations

import hashlib
import os
import queue
import signal
import subprocess
import sys
import threading
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
OUT = ROOT / "build/out"
OTHER = OUT / "other.img"


def digest() -> str:
    with OTHER.open("rb") as f:
        return hashlib.file_digest(f, "sha256").hexdigest()


def make_other_disk() -> None:
    """Диск с таблицей GPT, ESP с загрузчиком и разделом данных."""
    OTHER.unlink(missing_ok=True)
    with OTHER.open("wb") as f:
        f.truncate(256 << 20)
    subprocess.run(["sfdisk", "-q", OTHER], input="label: gpt\n,64MiB,U\n,,L\n", text=True, check=True)
    subprocess.run(["mke2fs", "-q", "-F", "-t", "ext4", "-L", "WINDOWS", "-E", f"offset={65 << 20}", OTHER, "180M"], check=True)


class Machine:
    def __init__(self) -> None:
        env = os.environ | {"AGOS_USB": "1", "AGOS_OTHER_DISK": str(OTHER)}
        self.proc = subprocess.Popen(
            ["build/run.sh"], cwd=ROOT, env=env, start_new_session=True,
            stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
        )
        self.text = ""
        self.mark = 0
        self.chunks: queue.Queue[bytes] = queue.Queue()
        threading.Thread(target=self.read, daemon=True).start()

    def read(self) -> None:
        while chunk := self.proc.stdout.read1(4096):
            self.chunks.put(chunk)

    def expect(self, what: str, seconds: int) -> str:
        """Ждёт строку после прошлой найденной."""
        deadline = time.time() + seconds
        while (at := self.text.find(what, self.mark)) < 0:
            if time.time() > deadline:
                raise AssertionError(f"не дождались «{what}» за {seconds} с")
            try:
                self.text += self.chunks.get(timeout=0.5).decode("utf-8", "replace")
            except queue.Empty:
                if self.proc.poll() is not None:
                    raise AssertionError(f"QEMU завершился до «{what}»") from None
        found = self.text[self.mark:at]
        self.mark = at + len(what)
        return found

    def run(self, command: str) -> str:
        # Маркер собирается в оболочке, чтобы не поймать эхо самой команды.
        self.proc.stdin.write(f"{command}; echo EN''D=$?=\n".encode())
        self.proc.stdin.flush()
        out = self.expect("END=", 30)
        return out + "=" + self.expect("=", 10)

    def stop(self) -> None:
        if self.proc.poll() is None:
            os.killpg(self.proc.pid, signal.SIGTERM)
            self.proc.wait(timeout=15)


def main() -> None:
    make_other_disk()
    before = digest()
    vm = Machine()
    try:
        vm.expect("login:", 180)
        vm.proc.stdin.write(b"root\n")
        vm.proc.stdin.flush()
        vm.expect("# ", 20)
        mounts = vm.run("cat /proc/mounts")
        assert "/dev/sda2 / " in mounts, f"корень не на флешке:\n{mounts}"
        assert "/dev/vd" not in mounts, f"чужой диск подключён:\n{mounts}"
        for dev in ("vda", "vda1", "vda2"):
            assert vm.run(f"cat /sys/class/block/{dev}/ro").rstrip().endswith("=0"), dev
            assert "1" in vm.run(f"cat /sys/class/block/{dev}/ro").split("\n")[1], f"{dev} открыт на запись"
        assert "=1" in vm.run("dd if=/dev/zero of=/dev/vda bs=512 count=1 conv=fsync"), "запись на чужой диск прошла"
        failed = vm.run("rc-status --crashed")
        print(vm.run("rc-status -a"))
        assert "crashed" not in failed.split("\n", 1)[1], failed
        vm.proc.stdin.write(b"poweroff\n")
        vm.proc.stdin.flush()
        vm.proc.wait(timeout=60)
    except (AssertionError, subprocess.TimeoutExpired) as e:
        print(vm.text[-6000:], file=sys.stderr)
        sys.exit(f"usb-boot: {e}")
    finally:
        vm.stop()
    if digest() != before:
        sys.exit("usb-boot: второй диск изменился")
    print("usb-boot: хорошо, загрузка с флешки, второй диск не изменился")


if __name__ == "__main__":
    main()
