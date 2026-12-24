#!/usr/bin/env python3
"""Образ грузится как USB-флешка и не меняет другой диск в том же ПК."""

from __future__ import annotations

import codecs
import functools
import hashlib
import http.server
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

    def run(self, command: str, seconds: int = 60) -> tuple[int, str]:
        # Маркер собирается в оболочке, чтобы не поймать эхо самой команды.
        self.send(f"{command}; echo EN''D=$?=\n")
        out = self.expect("END=", seconds).replace("\r", "")
        code = int(self.expect("=", 10))
        self.expect("# ", 10)
        return code, out.split("\n", 1)[1]

    def monitor(self, *commands: str) -> None:
        """Команды монитора QEMU: Ctrl-A C переключает туда и обратно."""
        self.send("\x01c")
        self.expect("(qemu)", 10)
        for command in commands:
            self.send(command + "\n")
            self.expect("(qemu)", 20)
        self.send("\x01c\n")
        self.expect("# ", 10)

    def stop(self) -> None:
        if self.proc.poll() is None:
            os.killpg(self.proc.pid, signal.SIGTERM)
            self.proc.wait(timeout=15)


def slow_stick(vm: Machine) -> None:
    """Прошивка прочитала ядро, а сама система видит флешку только через 15 секунд."""
    vm.expect("Linux version", 60)
    vm.send("\x01c")
    vm.expect("(qemu)", 10)
    vm.send("device_del stick\n")
    vm.expect("(qemu)", 10)
    time.sleep(15)
    vm.send("info usb\n")
    vm.expect("(qemu)", 10)
    assert "Mounting root" in vm.text, "система не дошла до поиска корня"
    assert "sda" not in vm.text, "флешка не исчезла, проверка ничего не проверяет"
    vm.send("device_add usb-storage,id=stick,drive=hd,removable=on\n")
    vm.expect("(qemu)", 10)
    vm.send("\x01c")


def dictation(vm: Machine) -> None:
    """Речь звучит в петлевой звуковой карте, её слышит настоящий agos-mic."""
    server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), functools.partial(http.server.SimpleHTTPRequestHandler, directory=str(OUT)))
    threading.Thread(target=server.serve_forever, daemon=True).start()
    try:
        assert vm.run(f"wget -q -O /tmp/speech.wav http://10.0.2.2:{server.server_port}/speech.wav")[0] == 0, "речь не скачалась"
    finally:
        server.shutdown()
    assert vm.run("modprobe snd-aloop && sleep 1 && cat /proc/asound/pcm")[0] == 0, "нет петлевой карты"
    # Микрофон слушает устройство 0, значит играть надо в устройство 1.
    vm.run("echo 'sleep 1; aplay -q -D plughw:Loopback,1 /tmp/speech.wav' > /tmp/say")
    vm.run("echo 'export XDG_RUNTIME_DIR=/run/user/1000; (sleep 5; echo) | agos-voice try ru' > /tmp/try")
    _, heard = vm.run("(sh /tmp/say &); time su -s /bin/sh agos /tmp/try")
    print(heard)
    assert "журнал" in heard.lower(), f"речь не распознана:\n{heard}"

    # Теперь как человек: правый Ctrl на клавиатуре держат пять секунд.
    vm.run("(sh /tmp/say &)")
    vm.monitor("sendkey ctrl_r 5000")
    time.sleep(2)
    assert vm.run("pidof arecord")[0] == 0, "клавиша не включила микрофон"
    vm.monitor("screendump /work/listening.ppm")
    time.sleep(12)
    assert vm.run("pidof arecord")[0], "микрофон остался включён"
    vm.monitor("screendump /work/screen.ppm")
    status = vm.run("grep -E 'Uid|CapEff' /proc/$(pidof agos-stt)/status; ps -o user,args | grep agos-; free -m")[1]
    print(status)
    assert "CapEff:\t0000000000000000" in status, "у распознавания остались права"


def main() -> None:
    make_other_disk()
    before = digest()
    vm = Machine()
    try:
        slow_stick(vm)
        try:
            vm.expect("login:", 120)
        except AssertionError:
            # На экране видно, где остановился init: в журнал порта он не пишет.
            vm.send("\x01cscreendump /work/screen.ppm\n")
            time.sleep(5)
            raise
        vm.send("root\n")
        vm.expect("# ", 20)
        _, mounts = vm.run("cat /proc/mounts")
        assert "/dev/sda2 / " in mounts, f"корень не на флешке:\n{mounts}"
        assert "/dev/vd" not in mounts, f"чужой диск подключён:\n{mounts}"
        for dev in ("vda", "vda1", "vda2"):
            assert vm.run(f"cat /sys/class/block/{dev}/ro") == (0, "1\n"), f"{dev} открыт на запись"
        assert vm.run("dd if=/dev/zero of=/dev/vda bs=512 count=1 conv=fsync")[0], "запись на чужой диск прошла"
        # Встроенная клавиатура ноутбука Марса (ASUS, 0b05:1869) и клавиатура USB.
        assert "hid-asus" in vm.run("modprobe -n -v hid:b0003g0001v00000B05p00001869")[1], "нет драйвера клавиатуры ASUS"
        assert "QEMU USB Keyboard" in vm.run("cat /proc/bus/input/devices")[1], "нет клавиатуры USB"
        assert "efivars efivarfs ro," in mounts, "настройки прошивки открыты на запись"
        time.sleep(20)
        print(vm.run("rc-status -a; ps -o user,args; su -s /bin/sh agos -c 'nmcli device; nmcli -t general'; cat /run/user/1000/desktop.log; ls /run/user/1000")[1])
        assert "crashed" not in vm.run("rc-status --crashed")[1], "служба упала"
        assert vm.run("pidof agos-shell labwc")[0] == 0, "экран не запущен"
        assert vm.run("test -e /run/user/1000/no-gpu")[0], "экран запустился не с первого раза"
        dictation(vm)
        # Модель грузится вместе с системой, сама, без входа человека.
        ask = "su -s /bin/sh agos -c 'agos-ask {}'"
        for _ in range(60):
            if vm.run(ask.format(""))[0] == 0:
                break
            time.sleep(2)
        else:
            raise AssertionError("модель не загрузилась:\n" + vm.run("tail -n 40 /var/log/agos-llm.log; free -m")[1])
        code, answer = vm.run(ask.format("Сколько будет 2+2? Ответь одним числом."), 120)
        assert code == 0 and "4" in answer, f"ИИ не ответил: {answer}"
        print(vm.run("cat /proc/uptime; free -m; df -m /; ps -o user,rss,args | grep -e llama -e agos-")[1])
        # Как человек: продиктованная фраза ещё в строке ввода, Enter отправляет её модели.
        time.sleep(7)
        vm.monitor("sendkey ret")
        time.sleep(4)
        busy = vm.run(ask.format("Ты тут?"), 60)[1]
        print("во время ответа на экран:", busy)
        time.sleep(25)
        vm.monitor("screendump /work/answer.ppm")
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
