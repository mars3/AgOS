#!/usr/bin/env python3
"""Образ грузится как USB-флешка и не меняет другой диск в том же ПК."""

from __future__ import annotations

import codecs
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
        self.decode = codecs.getincrementaldecoder("utf-8")("replace").decode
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
                self.text += self.decode(self.chunks.get(timeout=0.5))
            except queue.Empty:
                if self.proc.poll() is not None:
                    raise AssertionError(f"QEMU завершился до «{what}»") from None
        found = self.text[self.mark:at]
        self.mark = at + len(what)
        return found

    def send(self, text: str) -> None:
        self.proc.stdin.write(text.encode())
        self.proc.stdin.flush()

    def run(self, command: str) -> tuple[int, str]:
        # Маркер собирается в оболочке, чтобы не поймать эхо самой команды.
        self.send(f"{command}; echo EN''D=$?=\n")
        out = self.expect("END=", 60).replace("\r", "")
        code = int(self.expect("=", 10))
        self.expect("# ", 10)
        return code, out.split("\n", 1)[1]

    def screenshot(self) -> None:
        """Снимок экрана через монитор QEMU: Ctrl-A C переключает туда и обратно."""
        self.send("\x01c")
        self.expect("(qemu)", 10)
        self.send("screendump /work/screen.ppm\n")
        self.expect("(qemu)", 20)
        self.send("\x01c\n")
        self.expect("# ", 10)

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
        vm.send("root\n")
        vm.expect("# ", 20)
        _, mounts = vm.run("cat /proc/mounts")
        assert "/dev/sda2 / " in mounts, f"корень не на флешке:\n{mounts}"
        assert "/dev/vd" not in mounts, f"чужой диск подключён:\n{mounts}"
        for dev in ("vda", "vda1", "vda2"):
            assert vm.run(f"cat /sys/class/block/{dev}/ro") == (0, "1\n"), f"{dev} открыт на запись"
        assert vm.run("dd if=/dev/zero of=/dev/vda bs=512 count=1 conv=fsync")[0], "запись на чужой диск прошла"
        assert "efivars efivarfs ro," in mounts, "настройки прошивки открыты на запись"
        time.sleep(20)
        print(vm.run("rc-status -a; ps -o user,args; su -s /bin/sh agos -c 'nmcli device; nmcli -t general'; cat /run/user/1000/desktop.log; ls /run/user/1000")[1])
        vm.screenshot()
        assert "crashed" not in vm.run("rc-status --crashed")[1], "служба упала"
        assert vm.run("pidof agos-shell labwc")[0] == 0, "экран не запущен"
        assert vm.run("test -e /run/user/1000/no-gpu")[0], "экран запустился не с первого раза"
        vm.send("poweroff\n")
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
