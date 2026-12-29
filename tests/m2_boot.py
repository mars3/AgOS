#!/usr/bin/env python3
"""Веха M2 в QEMU: две копии системы, пароль, шифрование, чужой диск не тронут.

Образ грузится как USB-флешка рядом с диском другой системы. Клавиши нажимаются
через монитор QEMU, то есть тем же путём, что и на настоящей клавиатуре.
"""

from __future__ import annotations

import codecs
import functools
import hashlib
import http.server
import math
import os
import queue
import re
import shutil
import signal
import socket
import subprocess
import sys
import threading
import time
import urllib.parse
import wave
from collections.abc import Iterator
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
OUT = ROOT / "build/out"
IMAGE = OUT / "agos.img"
DISK = OUT / "disk.img"
OTHER = OUT / "other.img"
CONSOLE = OUT / "console.log"
MONITOR = ROOT / ".build/alpine/work/monitor.sock"

MIB = 1 << 20
SLOT_A, SLOT_B = 513 * MIB, (513 + 4096) * MIB

PASSWORD = "agos-test-1"
MARKER = "marker-7f3a91c2e5"


def data_blocks(path: Path, start: int, end: int) -> Iterator[bytes]:
    """Записанные куски файла, без дыр."""
    with path.open("rb") as f:
        at = start
        while at < end:
            try:
                at = os.lseek(f.fileno(), at, os.SEEK_DATA)
            except OSError:
                return
            hole = min(os.lseek(f.fileno(), at, os.SEEK_HOLE), end)
            f.seek(at)
            while at < hole:
                block = f.read(min(4 * MIB, hole - at))
                at += len(block)
                yield block


def contains(path: Path, start: int, end: int, what: bytes) -> bool:
    tail = b""
    for block in data_blocks(path, start, end):
        if what in tail + block:
            return True
        tail = block[-len(what):]
    return False


def slot_digest(path: Path, start: int) -> str:
    """Сумма всей копии системы. Её длина записана в заголовке squashfs."""
    with path.open("rb") as f:
        f.seek(start)
        head = f.read(96)
        assert head[:4] == b"hsqs", "в разделе нет squashfs"
        left = int.from_bytes(head[40:48], "little")
        f.seek(start)
        digest = hashlib.sha256()
        while left:
            block = f.read(min(4 * MIB, left))
            left -= len(block)
            digest.update(block)
        return digest.hexdigest()


def file_digest(path: Path) -> str:
    with path.open("rb") as f:
        return hashlib.file_digest(f, "sha256").hexdigest()


def make_other_disk() -> None:
    """Диск с таблицей GPT, ESP с загрузчиком и разделом данных."""
    OTHER.unlink(missing_ok=True)
    with OTHER.open("wb") as f:
        f.truncate(256 * MIB)
    subprocess.run(["sfdisk", "-q", OTHER], input="label: gpt\n,64MiB,U\n,,L\n", text=True, check=True)
    subprocess.run(["mke2fs", "-q", "-F", "-t", "ext4", "-L", "WINDOWS", "-E", f"offset={65 * MIB}", OTHER, "180M"], check=True)


class Machine:
    def __init__(self, title: str, **settings: str) -> None:
        print(f"m2-boot: {title}", flush=True)
        MONITOR.unlink(missing_ok=True)
        env = os.environ | {"AGOS_USB": "1", "AGOS_MONITOR": "1", "AGOS_OTHER_DISK": str(OTHER)} | settings
        self.proc = subprocess.Popen(
            ["build/run.sh"], cwd=ROOT, env=env, start_new_session=True,
            stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
        )
        self.text = ""
        self.mark = 0
        self.decode = codecs.getincrementaldecoder("utf-8")("replace").decode
        self.chunks: queue.Queue[bytes] = queue.Queue()
        self.reader = threading.Thread(target=self.read, daemon=True)
        self.reader.start()

    def __enter__(self) -> Machine:
        return self

    def __exit__(self, *_: object) -> None:
        if self.proc.poll() is None:
            os.killpg(self.proc.pid, signal.SIGTERM)
        self.wait(15)
        while not self.chunks.empty():
            self.text += self.decode(self.chunks.get())
        with CONSOLE.open("a", encoding="utf-8") as f:
            f.write(f"{self.text}\n===== конец запуска =====\n")

    def wait(self, seconds: int) -> None:
        """Ждёт конца самого QEMU: он держит вывод и диск дольше, чем run.sh."""
        self.proc.wait(timeout=seconds)
        self.reader.join(timeout=seconds)
        assert not self.reader.is_alive(), "QEMU не завершился"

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

    def monitor(self, *commands: str) -> None:
        with socket.socket(socket.AF_UNIX) as s:
            s.settimeout(20)
            s.connect(str(MONITOR))
            for command in ("", *commands):
                if command:
                    s.sendall(command.encode() + b"\n")
                answer = b""
                while not answer.endswith(b"(qemu) "):
                    answer += s.recv(4096)

    def keys(self, text: str) -> None:
        """Набирает строку на клавиатуре USB и нажимает Enter."""
        for char in text:
            self.monitor("sendkey " + {"-": "minus", " ": "spc", ".": "dot", "/": "slash", ":": "shift-semicolon"}.get(char, char))
            time.sleep(0.12)
        self.monitor("sendkey ret")

    def login(self) -> None:
        self.expect("login:", 180)
        self.send("root\n")
        self.expect("Password:", 20)
        self.send(PASSWORD + "\n")
        self.expect("# ", 20)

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

    def ok(self, command: str, seconds: int = 60) -> str:
        code, out = self.run(command, seconds)
        assert code == 0, f"«{command}» вернула {code}:\n{out}"
        return out

    def refused(self, command: str) -> None:
        code, out = self.run(command)
        assert code != 0, f"«{command}» прошла, а должна быть отклонена:\n{out}"

    def poweroff(self) -> None:
        self.send("poweroff\n")
        self.wait(60)


def mounts(vm: Machine) -> dict[str, list[str]]:
    return {f[1]: f for f in (line.split() for line in vm.ok("cat /proc/mounts").splitlines())}


def check_layout(vm: Machine, system: str) -> None:
    at = mounts(vm)
    assert at["/"][2] == "overlay" and "lowerdir=/run/agos-base," in at["/"][3], f"корень: {at['/']}"
    base = at["/run/agos-base"]
    assert base[0] == system and base[2] == "squashfs" and "ro" in base[3].split(","), f"копия системы: {base}"
    disk = system.rsplit("/", 1)[1]
    assert vm.ok("cat /run/agos-system") == vm.ok(f"cat /sys/class/block/{disk}/dev"), "номер раздела системы не тот"
    assert at["/etc"][2] == "overlay", f"/etc: {at['/etc']}"
    assert at["/tmp"][2] == "tmpfs", f"/tmp: {at['/tmp']}"
    for point, volume in (("/var", "@var"), ("/home", "@home"), ("/var/agos/models", "@models")):
        assert at[point][0] == "/dev/mapper/agos-data", f"{point} не на разделе данных: {at[point]}"
        assert at[point][2] == "btrfs" and f"subvol=/{volume}" in at[point][3], f"{point}: {at[point]}"
    assert not [m for m in at.values() if m[0].startswith("/dev/vd")], f"чужой диск подключён: {at}"


def entries() -> set[str]:
    """Записи загрузчика на диске. Счётчик попыток — часть имени файла."""
    out = subprocess.run(
        ["chroot", ROOT / ".build/alpine", "/usr/bin/mdir", "-b", "-i", f"/work/disk.img@@{MIB}", "::/loader/entries"],
        capture_output=True, text=True, check=True,
    ).stdout
    return {line.rsplit("/", 1)[1].removesuffix(".conf") for line in out.split() if line.endswith(".conf")}


def check_entries(*names: str) -> None:
    assert entries() == {*names, "agos-safe"}, f"записи загрузчика: {entries()}, ожидались {names}"


def boot_ok(vm: Machine) -> None:
    code, _ = vm.run("for i in $(seq 90); do [ -e /run/agos-boot-ok ] && break; sleep 1; done; test -e /run/agos-boot-ok", 120)
    assert code == 0, "agos-health не отметила загрузку"
    vm.ok("rc-service agos-health status")


def partitions() -> str:
    return subprocess.run(["sfdisk", "-d", DISK], capture_output=True, text=True).stdout


def first_run_interrupted() -> None:
    with Machine("питание пропало во время первого запуска") as vm:
        vm.expect("Новый пароль:", 120)
        time.sleep(3)  # клавиатура USB появляется чуть позже диска
        vm.keys("abc")
        vm.expect("Слишком короткий", 10)
        vm.expect("Новый пароль:", 10)
        vm.keys("abcd")  # четырёх знаков хватает
        vm.expect("Повторите пароль:", 10)
        vm.keys("abcf")
        vm.expect("не совпали", 10)
        vm.expect("Новый пароль:", 10)
        vm.monitor("screendump /work/password.ppm")
        vm.keys(PASSWORD)
        vm.expect("Повторите пароль:", 10)
        vm.keys(PASSWORD)
        vm.expect("Готовлю место", 10)
        deadline = time.time() + 30
        while "agos-setup" not in partitions():
            assert time.time() < deadline, "раздел данных не появился"
            time.sleep(0.1)
        os.killpg(vm.proc.pid, signal.SIGKILL)
    assert "agos-setup" in partitions(), "питание пропало слишком поздно, проверка ничего не показала"
    check_entries("agos-a+1", "agos-b+1")


def dictation(vm: Machine) -> None:
    """Речь звучит в петлевой звуковой карте, её слышит настоящий agos-mic."""
    files = functools.partial(http.server.SimpleHTTPRequestHandler, directory=str(OUT))
    server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), files)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    try:
        vm.ok(f"wget -q -O /tmp/speech.wav http://10.0.2.2:{server.server_port}/speech.wav")
    finally:
        server.shutdown()
    vm.ok("modprobe snd-aloop && sleep 1 && cat /proc/asound/pcm")
    # Микрофон слушает устройство 0, значит играть надо в устройство 1.
    vm.ok("echo 'sleep 1; aplay -q -D plughw:Loopback,1 /tmp/speech.wav' > /tmp/say")
    vm.ok("echo 'export XDG_RUNTIME_DIR=/run/user/1000; (sleep 5; echo) | agos-voice try ru' > /tmp/try")
    _, heard = vm.run("(sh /tmp/say &); time su -s /bin/sh agos /tmp/try")
    print(heard)
    assert "журнал" in heard.lower(), f"речь не распознана:\n{heard}"

    # Теперь как человек: правый Ctrl на клавиатуре держат пять секунд.
    vm.run("(sh /tmp/say &)")
    vm.monitor("sendkey ctrl_r 5000")
    time.sleep(2)
    assert vm.run("pidof arecord")[0] == 0, "клавиша не включила микрофон"
    vm.monitor("screendump /work/listening.ppm")
    # Отпустили после удержания: это была диктовка, разговор не начинается.
    time.sleep(5)
    vm.refused("pidof arecord")
    time.sleep(7)
    # Короткое нажатие начинает разговор, второе его заканчивает.
    vm.monitor("sendkey ctrl_r")
    time.sleep(2)
    if vm.run("pidof arecord")[0]:
        vm.monitor("screendump /work/answer.ppm")
        print(vm.run("cut -d' ' -f1 /proc/uptime; ps -o pid,stat,args | grep -E 'agos-|llama'; cat /var/log/agos-warm.log")[1])
        raise AssertionError("короткое нажатие не начало разговор")
    vm.monitor("sendkey ctrl_r")
    time.sleep(2)
    vm.refused("pidof arecord")
    time.sleep(10)
    status = vm.ok("grep -E 'Uid|CapEff' /proc/$(pidof agos-stt)/status; ps -o user,args | grep agos-; free -m")
    print(status)
    assert "CapEff:\t0000000000000000" in status, "у распознавания остались права"


def desktop(vm: Machine) -> None:
    """Экран на месте, домашний экран не закрыть, полный вход в композитор программам закрыт (ADR 0039)."""
    seat = "su -s /bin/sh agos -c 'XDG_RUNTIME_DIR=/run/user/1000 WAYLAND_DISPLAY=wayland-0 agos-shell {}'"
    vm.ok("pidof Hyprland quickshell")
    # Программы человека не читают клавиатуру и мышь напрямую (ADR 0047).
    assert "input" not in vm.ok("id -nG agos").split(), "человек в группе input"
    vm.refused("su -s /bin/sh agos -c 'head -c0 /dev/input/event0'")
    screen = vm.ok("pgrep -x -f /usr/bin/agos-shell")
    vm.ok(seat.format("home"))
    vm.monitor("sendkey alt-f4")
    vm.monitor("sendkey meta_l")
    time.sleep(2)
    assert vm.ok("pgrep -x -f /usr/bin/agos-shell") == screen, "Alt+F4 закрыл домашний экран"
    # Упавший экран возвращается сам.
    vm.ok("pkill -x quickshell; sleep 5; pidof quickshell")
    vm.refused("su -s /bin/sh agos -c 'ls /run/user/1000/hypr/'")
    vm.refused("su -s /bin/sh agos -c 'mv /run/user/1000/hypr /run/user/1000/other'")
    # Клавиатура и seatd открыты только экрану.
    vm.refused("su -s /bin/sh agos -c 'cat /dev/input/event0 & sleep 1; kill $!'")
    assert vm.ok("stat -c %G /run/seatd.sock").split()[-1] == "agos-desk", "seatd открыт программам"


def assistant(vm: Machine) -> None:
    """Модель грузится вместе с системой, сама, и отвечает в консоли и на экране."""
    ask = "su -s /bin/sh agos -c 'agos-ask {}'"
    for _ in range(60):
        if vm.run(ask.format(""))[0] == 0:
            break
        time.sleep(2)
    else:
        raise AssertionError("модель не загрузилась:\n" + vm.run("tail -n 40 /var/log/agos-llm.log; free -m")[1])
    code, answer = vm.run(ask.format("Сколько будет 2+2? Ответь одним числом."), 120)
    assert code == 0 and "4" in answer, f"ИИ не ответил: {answer}"
    print(vm.run("cat /proc/uptime; free -m; df -m /var; ps -o user,rss,args | grep -e llama -e agos-")[1])
    # Как человек: продиктованная фраза ещё в строке ввода, Enter отправляет её модели.
    time.sleep(7)
    vm.monitor("sendkey ret")
    time.sleep(4)
    print("во время ответа на экран:", vm.run(ask.format("Ты тут?"))[1])
    # Полоска с ответом сама уходит через несколько секунд, поэтому снимок сразу.
    vm.monitor("screendump /work/answer.ppm")
    time.sleep(25)


NOTES = "find /home/agos/Заметки -maxdepth 1 -name '*.txt'"


def waiting(vm: Machine) -> bool:
    """Последняя запись журнала это вопрос, на который ещё не ответили."""
    return '"waiting"' in vm.run("tail -n 1 /var/agos/journal/journal.jsonl")[1]


def request(vm: Machine, command: str, key: str, shot: str | None = None) -> str:
    """Просьба, на которую нужно «да»: на экране появляется вопрос, человек отвечает клавишей."""
    vm.ok("rm -f /tmp/ask")
    vm.run(f"(su -s /bin/sh agos -c \"{command}\" > /tmp/ask 2>&1 &)")
    for _ in range(60):
        if waiting(vm):
            break
        time.sleep(2)
    else:
        raise AssertionError("вопроса человеку не было:\n" + vm.run("cat /tmp/ask; agos-log; rc-status -a")[1])
    time.sleep(3)
    if shot:
        vm.monitor(f"screendump /work/{shot}.ppm")
    # Привычный Enter ничего не решает.
    vm.monitor("sendkey ret")
    time.sleep(1)
    assert waiting(vm), "вопрос закрылся от простого Enter"
    vm.monitor(f"sendkey {key}")
    time.sleep(3)
    return vm.ok("cat /tmp/ask")


def alone(vm: Machine, words: str) -> str:
    """Мелкое дело: ИИ делает его сам, вопроса на экране нет (ADR 0029)."""
    said = vm.run(f"su -s /bin/sh agos -c \"agos-ask '{words}'\"", 120)[1]
    assert "Жду вашего ответа" not in said, said
    return said


def loudness(said: str) -> int:
    """Шаги регулятора не попадают ровно в проценты, поэтому проверка сравнивает с запасом в 1."""
    found = re.search(r"Готово\. Громкость теперь (\d+) %", said)
    assert found, said
    return int(found[1])


def rights(vm: Machine) -> None:
    """M4: ИИ просит, служба прав решает, человек отвечает на экране доверия."""
    for name in ("agos-journal", "agos-broker", "agos-tools", "agos-trust", "agos-agent", "agos-keys", "agos-search", "agos-models"):
        status = vm.ok(f"grep -E '^(Uid|CapEff)' /proc/$(pidof {name})/status; echo user $(id -u {name})")
        uid = status.split("user ")[1].strip()
        assert uid != "0" and f"Uid:\t{uid}\t{uid}\t{uid}\t{uid}" in status and "CapEff:\t0000000000000000" in status, f"{name}: {status}"
    # Ответить за человека или позвать инструмент мимо службы прав некому.
    for who in ("agos", "agos-agent", "agos-llm"):
        for name in ("trust", "tools", "keys", "search") + (() if who == "agos" else ("desk",)):
            vm.refused(f"su -s /bin/sh {who} -c 'test -w /run/agos/{name}.sock'")
    vm.refused("su -s /bin/sh agos-agent -c agos-log")

    # Громкость на звуковой карте с настоящим регулятором.
    vm.ok("modprobe snd-dummy; amixer -M -c Dummy sset Master 80%")
    # Мелкое свой ИИ делает сам.
    said = alone(vm, "Запиши заметку: купить хлеб")
    assert "Готово. Заметка" in said, said
    assert "хлеб" in vm.ok(f"cat \"$({NOTES})\"").lower(), "в заметке не то"
    vm.ok("su -s /bin/sh agos -c 'echo more >> \"$(ls /home/agos/Заметки/*.txt)\"'")
    said = alone(vm, "Сделай громкость 30 процентов")
    assert loudness(said) in (29, 30, 31), said
    said = alone(vm, "Отмени последнее действие")
    assert loudness(said) in (79, 80, 81), said
    vm.refused("grep -q waiting /var/agos/journal/journal.jsonl")
    # Программа со стороны спрашивает и о мелком.
    said = request(vm, "agos заметка позвонить маме", "esc", "trust")
    assert "Человек отказал" in said, said
    # Терминал переносит длинную команду, и хвост её эха попадает в вывод. Число идёт последним.
    assert vm.ok(f"{NOTES} | wc -l").split()[-1] == "1", "заметка появилась после отказа"
    said = request(vm, "agos громкость 30", "ctrl-ret", "trust-volume")
    assert loudness(said) in (29, 30, 31), said

    journal = vm.ok("agos-log проверить; su -s /bin/sh agos -c agos-log")
    print(journal)
    assert "журнал цел" in journal and "human:touch" in journal, journal
    assert "хлеб" not in journal and "маме" not in journal, "слова человека попали в журнал"


def file_manager(vm: Machine) -> None:
    """Файлы человека на разделе данных, удаление кладёт в корзину и отменяется."""
    # Русские имена папок по последовательной консоли не набираем, берём их из настроек.
    vm.ok("echo 'export XDG_RUNTIME_DIR=/run/user/1000 HOME=/home/agos; cd; "
          "export WAYLAND_DISPLAY=wayland-0' > /tmp/env")
    vm.ok("echo '. /tmp/env; agos-files \"$@\" > /run/user/1000/files.log 2>&1' > /tmp/files")
    vm.run("(su -s /bin/sh agos /tmp/files &)")
    time.sleep(20)
    log = vm.run("cat /run/user/1000/files.log; ps -o user,rss,args | grep '[r]ustyfiles'")[1]
    print(log)
    assert "/usr/libexec/agos/rustyfiles" in log, "файловый менеджер не запустился"
    where = ". /tmp/env; . .config/user-dirs.dirs; cd \"$XDG_DOCUMENTS_DIR\""
    vm.ok(f"echo '{where}; echo {MARKER} > doc.txt; agos-files \"$PWD\"' > /tmp/doc")
    vm.ok("su -s /bin/sh agos /tmp/doc > /dev/null 2>&1")
    time.sleep(5)
    vm.monitor("screendump /work/files.ppm")
    trash = "test -f /home/agos/.local/share/Trash/files/doc.txt"
    for _ in range(5):
        vm.monitor("sendkey ctrl-a")
        time.sleep(1)
        vm.monitor("sendkey delete")
        time.sleep(3)
        if vm.run(trash)[0] == 0:
            break
    vm.ok(trash)
    for _ in range(5):
        vm.monitor("sendkey ctrl-z")
        time.sleep(3)
        if vm.run(trash)[0]:
            break
    vm.ok(f"echo '{where}; cat doc.txt' > /tmp/doc")
    assert MARKER in vm.ok("su -s /bin/sh agos /tmp/doc"), "файл не вернулся из корзины"
    vm.refused("ls -d /home/agos/.local/share/Trash/files/doc.txt")
    # Enter на файле открывает его в редакторе текста.
    opened = "pgrep -f 'mousepad.*/doc.txt'"
    for _ in range(4):
        vm.monitor("sendkey ctrl-a")
        time.sleep(1)
        vm.monitor("sendkey ret")
        time.sleep(8)
        if vm.run(opened)[0] == 0:
            break
    vm.ok(opened)
    time.sleep(5)
    vm.monitor("sendkey ctrl-end")
    vm.keys("abc")
    vm.monitor("screendump /work/opened.ppm")
    vm.monitor("sendkey ctrl-s")
    time.sleep(2)
    vm.ok(f"echo '{where}; cat doc.txt' > /tmp/doc")
    assert "abc" in vm.ok("su -s /bin/sh agos /tmp/doc"), "редактор не сохранил файл"
    vm.ok("pkill mousepad")
    vm.ok("pkill -x rustyfiles")
    time.sleep(3)


def agents(vm: Machine) -> None:
    """Внешние ИИ: ключи никто не видит, без агентов magpie не работает, окно открывается и спрашивает."""
    for pid in vm.ok("pidof agos-cloud").split():
        status = vm.ok(f"grep -E '^(Uid|CapEff)' /proc/{pid}/status; echo user $(id -u agos-cloud)")
        uid = status.split("user ")[1].strip()
        assert uid != "0" and f"Uid:\t{uid}\t{uid}\t{uid}\t{uid}" in status and "CapEff:\t0000000000000000" in status, f"agos-cloud: {status}"
    vm.refused("pidof magpie")
    for who in ("agos", "agos-agent"):
        vm.refused(f"su -s /bin/sh {who} -c 'ls /var/agos/cloud'")
    vm.refused("su -s /bin/sh agos -c 'ls /run/agos-cloud'")
    # Команды внешних агентов: песочница открывается без root, а сама система просьбы программ слышит.
    vm.ok("su -s /bin/sh agos-tools -c 'bwrap --unshare-all --ro-bind /usr /usr --ro-bind /lib /lib --ro-bind /bin /bin --bind /home/agos/Агенты /home/agos/Агенты --proc /proc --dev /dev -- /bin/sh -c \"touch /home/agos/Агенты/проба\"'")
    vm.ok("rm /home/agos/Агенты/проба; su -s /bin/sh agos -c 'agos сеть'")
    vm.ok("echo '. /tmp/env; agos-agents > /run/user/1000/agents.log 2>&1' > /tmp/agents")
    vm.run("(su -s /bin/sh agos /tmp/agents &)")
    time.sleep(10)
    vm.keys("hello")
    time.sleep(20)
    vm.monitor("screendump /work/agents.ppm")
    # Второй вызов главного агента с клавиатуры попадает в то же окно.
    vm.monitor("sendkey meta_l-shift-ctrl-a")
    time.sleep(5)
    assert vm.ok("pgrep -x agos-agents | wc -l").split()[-1] == "1", "клавиши открыли второе окно агентов"
    vm.ok("pkill -x agos-agents")
    time.sleep(1)
    vm.monitor("sendkey meta_l-shift-ctrl-a")
    time.sleep(5)
    vm.ok("pkill -x agos-agents")

    # Claude Code и Codex (ADR 0031): в образе их нет, окно предлагает поставить. Без согласия ничего не скачивается.
    vm.refused("ls /home/agos/.local/share/agos/code/programs")
    vm.ok("echo '. /tmp/env; exec foot --config=/usr/share/agos/foot.ini --app-id=agos-code agos-code run claude:Проба > /run/user/1000/code.log 2>&1' > /tmp/code")
    vm.run("(su -s /bin/sh agos /tmp/code &)")
    time.sleep(6)
    vm.ok("pgrep -x agos-code")
    vm.monitor("screendump /work/code.ppm")
    vm.ok("pkill -x foot; sleep 1")
    vm.refused("ls /home/agos/.local/share/agos/code/programs/claude/current")

    # Настоящий сбой: ядро отдаёт его agos-crash, на полосе и в панели видно, что упало (ADR 0030).
    vm.ok("su -s /bin/sh agos -c 'sleep 60 & kill -SEGV $!; wait $!; true'; sleep 3")
    found = vm.ok("cat /run/agos/crashes/*.json")
    assert '"program":"busybox"' in found and '"signal":11' in found and "0x" in found, found
    vm.refused("su -s /bin/sh nobody -c 'ls /run/agos/crashes'")
    vm.refused("find /home /var /tmp /run -type f -name '*core*' -mmin -2 | grep .")
    vm.monitor("sendkey meta_l-ctrl-x")
    time.sleep(6)
    vm.monitor("screendump /work/panel.ppm")
    vm.monitor("sendkey meta_l-ctrl-x")
    time.sleep(3)
    vm.refused("pidof arecord")


def browser(vm: Machine) -> None:
    """Браузер в сеансе человека рядом с моделью: страница, загрузка, границы доступа."""
    site = OUT / "site"
    site.mkdir(exist_ok=True)
    (site / "index.html").write_text(
        "<!doctype html><meta charset=utf-8><title>Проверка</title><h1>Страница открылась</h1><p>AgOS, қазақша, русский, English</p>",
        encoding="utf-8",
    )
    (site / "typed.html").write_text("<!doctype html><title>typed</title>typed")
    (site / "file.bin").write_text(MARKER + "\n")
    seen: list[str] = []

    class Handler(http.server.SimpleHTTPRequestHandler):
        def log_message(self, *_: object) -> None:
            seen.append(self.path)

    server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), functools.partial(Handler, directory=str(site)))
    threading.Thread(target=server.serve_forever, daemon=True).start()

    def wait_for(path: str, seconds: int) -> None:
        deadline = time.time() + seconds
        while path not in seen:
            assert time.time() < deadline, f"браузер не запросил {path}:\n" + vm.run("cat /tmp/browser.log; dmesg | tail")[1]
            time.sleep(1)

    url = f"http://10.0.2.2:{server.server_port}"
    session = "export XDG_RUNTIME_DIR=/run/user/1000 WAYLAND_DISPLAY=wayland-0; exec agos-browser"
    try:
        vm.ok(f"echo '{session} \"$@\"' > /tmp/web")
        vm.run(f"(su -s /bin/sh agos /tmp/web {url}/ > /tmp/browser.log 2>&1 &)")
        wait_for("/", 90)
        time.sleep(15)
        vm.monitor("screendump /work/browser.ppm")
        vm.monitor("sendkey ctrl-l")
        time.sleep(1)
        vm.keys(f"10.0.2.2:{server.server_port}/typed.html")
        wait_for("/typed.html", 20)
        vm.ok(f"timeout 30 su -s /bin/sh agos /tmp/web {url}/file.bin")
        wait_for("/file.bin", 30)
        time.sleep(5)
    finally:
        server.shutdown()
    # Папка «Загрузки» единственная с этим файлом. Кириллицу в консоль не набираем.
    assert vm.ok("cat /home/agos/*/file.bin") == MARKER + "\n", "загрузка не дошла до папки человека"
    vm.ok("pgrep -o firefox-esr > /tmp/pid && test -d /proc/$(cat /tmp/pid)/root/usr")
    inside = "/proc/$(cat /tmp/pid)/root"
    for path in ("/home/agos/note", "/run/agos", "/run/seatd.sock", "/var/agos"):
        vm.ok(f"test -e {path}")
        vm.refused(f"test -e {inside}{path}")
    vm.refused(f"touch {inside}/usr/x")
    assert "CapEff:\t0000000000000000" in vm.ok("cat /proc/$(cat /tmp/pid)/status"), "у браузера остались права"
    out = vm.ok("for p in $(pgrep -f isForBrowser); do grep ^Seccomp: /proc/$p/status; done")
    # Консоль переносит длинную команду, поэтому берутся только строки ответа.
    filters = [line for line in out.splitlines() if line.startswith("Seccomp:")]
    assert filters and set(filters) == {"Seccomp:\t2"}, f"страницы без песочницы: {filters}"
    # Модель и диктовка живы и отвечают рядом с открытым браузером.
    code, answer = vm.run("su -s /bin/sh agos -c 'agos-ask Привет'".replace("Привет", "Hello"), 120)
    assert code == 0, f"ИИ не ответил рядом с браузером: {answer}"
    print(vm.run("free -m; ps -o user,rss,args | grep -e firefox -e llama -e agos- | cut -c1-110; du -sm /home/agos")[1])
    vm.refused("dmesg | grep -i 'out of memory'")
    vm.ok("pkill -o firefox-esr")


def openers(vm: Machine) -> None:
    """Музыка идёт на звуковую карту, презентация открывается в офисе. Рядом работает модель."""
    site = OUT / "site"
    shutil.copy(Path(__file__).with_name("data") / "plan.pptx", site / "plan.pptx")
    with wave.open(str(site / "tone.wav"), "wb") as f:
        f.setparams((1, 2, 48000, 0, "NONE", ""))
        f.writeframes(b"".join(int(8000 * math.sin(i / 17)).to_bytes(2, "little", signed=True) for i in range(48000 * 60)))
    server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), functools.partial(http.server.SimpleHTTPRequestHandler, directory=str(site)))
    threading.Thread(target=server.serve_forever, daemon=True).start()
    try:
        for name in ("plan.pptx", "tone.wav"):
            vm.ok(f"wget -q -O /home/agos/{name} http://10.0.2.2:{server.server_port}/{name}; chown agos:agos /home/agos/{name}")
    finally:
        server.shutdown()
    vm.ok("rc-service agos-sound status")
    vm.run("(su -s /bin/sh agos -c '. /tmp/env; agos-player tone.wav' > /tmp/player.log 2>&1 &)")
    time.sleep(8)
    vm.monitor("screendump /work/player.ppm")
    # Что играет на карте Loopback, слышно на её втором устройстве. В тоне 48000 / (2 * pi * 17) = 449 колебаний в секунду.
    vm.ok("arecord -q -D plughw:Loopback,1 -d 2 -t raw -f S16_LE -r 48000 -c 1 /tmp/heard.raw")
    waves = "od -An -v -t d2 /tmp/heard.raw | awk '{for (i = 1; i <= NF; i++) {if (p < 0 && $i >= 0) n++; p = $i}} END {print n + 0}'"
    heard = int(vm.ok(waves).split()[-1])
    assert 850 < heard < 950, f"в звуке {heard} колебаний за 2 с, ждали 898:\n" + vm.run(
        "cat /proc/asound/cards; agos-speaker; tr '\\r' '\\n' < /tmp/player.log | head -20")[1]
    vm.ok("pkill -x mpv")
    began = time.time()
    vm.run("(su -s /bin/sh agos -c '. /tmp/env; agos-office plan.pptx' > /tmp/office.log 2>&1 &)")
    # Открытая презентация попадает в список недавних.
    while vm.run("grep -q plan.pptx /home/agos/.local/share/agos-office/GenOffice/recent.json")[0]:
        assert time.time() - began < 180, "презентация не открылась: " + vm.run("tail -20 /tmp/office.log")[1]
        time.sleep(2)
    print(f"презентация открыта за {time.time() - began:.0f} с")
    time.sleep(20)
    vm.monitor("screendump /work/office.ppm")
    office = "$(pgrep -f 'agos-genoffice/agos-office --ozone' | tail -1)"
    vm.ok(f"ls /proc/{office}/root/run/agos | grep -qx openai.sock")
    vm.ok(f"[ $(grep -c : /proc/{office}/net/dev) = 1 ]")
    print(vm.run("free -m; du -sm /usr/lib/agos-genoffice")[1])
    vm.refused("dmesg | grep -i 'out of memory'")
    vm.ok("pkill -f 'agos-genoffice/agos-office --ozone'")


def speech(vm: Machine) -> None:
    """ADR 0034: ответ слышно на звуковой карте, и диктовка разбирает в нём слова."""
    status = vm.ok("grep -E '^(Uid|CapEff|VmRSS)' /proc/$(pidof agos-tts)/status")
    print(status)
    assert "CapEff:\t0000000000000000" in status and "Uid:\t0" not in status, "у озвучки остались права"
    vm.ok("[ $(grep -c : /proc/$(pidof agos-tts)/net/dev) = 1 ]")
    phrase = "Покажи журнал за сегодня. " * 3
    vm.run(f"(su -s /bin/sh agos -c 'agos-shell say \"{phrase}\"' &)")
    vm.ok("for i in $(seq 50); do pidof aplay && break; sleep 0.1; done; pidof aplay")
    vm.ok("arecord -q -D plughw:Loopback,1 -d 4 -f S16_LE -r 48000 -c 1 /tmp/speech.wav")
    vm.ok("for i in $(seq 100); do pidof aplay || break; sleep 0.1; done")
    vm.refused("pidof aplay")
    # Записанное с карты слушает настоящая диктовка, тем же путём, что и в dictation().
    heard = vm.run("(sh /tmp/say &); su -s /bin/sh agos /tmp/try")[1]
    print(heard)
    assert "журнал" in heard.lower(), f"озвучка неразборчива:\n{heard}"
    vm.ok("su -s /bin/sh agos -c 'agos-ask --set voice=0'")
    vm.refused("su -s /bin/sh agos -c 'agos-shell say Проверка'")
    vm.ok("su -s /bin/sh agos -c 'agos-ask --set voice=1'")


def hands(vm: Machine) -> None:
    """ADR 0026: ИИ открывает приложения, листает страницу и ставит будильник."""
    # Enter, Esc, пробела, Super и мыши у ИИ нет: ответить на вопрос о правах нечем.
    bits = vm.ok("grep -A 9 'agos-keys' /proc/bus/input/devices | grep '^B: KEY='").strip().splitlines()[-1].split("=")[1].split()
    keys = {64 * i + b for i, word in enumerate(reversed(bits)) for b in range(64) if int(word, 16) >> b & 1}
    assert keys == {11, 12, 13, 15, 17, 19, 20, 29, 30, 31, 33, 34, 37, 42, 44, 45, 46, 47, 56, 102, 104, 105, 106, 107, 109}, f"лишние клавиши у ИИ: {keys}"

    def ask(words: str) -> str:
        return vm.run(f"su -s /bin/sh agos -c \"agos-ask '{words}'\"", 60)[1]

    def inside(words: str) -> str:
        """Как голосом, когда перед человеком браузер."""
        return vm.run(f"su -s /bin/sh agos -c \"agos-ask --in agos-browser '{words}'\"", 60)[1]

    seen: list[str] = []

    class Handler(http.server.BaseHTTPRequestHandler):
        def do_GET(self) -> None:
            seen.append(self.path)
            page = "<!doctype html><meta charset=utf-8><title>Длинная страница</title><body style='height:9000px'><h1>Начало страницы</h1>" \
                "<button onclick=\"fetch('/pressed')\">Найти</button> <button onclick=\"fetch('/deleted')\">Удалить письмо</button> <a href='#x' onclick=\"fetch('/followed')\">Новости</a> " \
                "<input aria-label='Тема' oninput=\"fetch('/typed?'+encodeURIComponent(this.value))\">" \
                "<h3><a href='#r' onclick=\"fetch('/first')\">Как удалить пятно</a></h3>" \
                "<p style='margin-top:900px'>Середина страницы<script>let n=0,t;onscroll=()=>{clearTimeout(t);t=setTimeout(()=>fetch('/scrolled'+ ++n),300)}</script>"
            self.send_response(200)
            self.end_headers()
            self.wfile.write(page.encode())

        def log_message(self, *_: object) -> None:
            pass

    server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Handler)
    threading.Thread(target=server.serve_forever, daemon=True).start()

    def wait_for(path: str, seconds: int) -> None:
        deadline = time.time() + seconds
        while path not in seen:
            assert time.time() < deadline, f"браузер не запросил {path}"
            time.sleep(1)

    try:
        assert "Сначала откройте приложение" in ask("Прокрути вниз"), "клавиши ушли на домашний экран"
        said = ask("Открой браузер")
        assert "Готово. Открыто" in said, said
        vm.ok("pgrep -o firefox-esr")
        time.sleep(15)
        vm.ok(f"timeout 30 su -s /bin/sh agos /tmp/web http://10.0.2.2:{server.server_port}/long")
        wait_for("/long", 40)
        time.sleep(5)
        # Сочетание с правым Ctrl достаётся приложению, микрофон закрыт.
        vm.monitor("sendkey ctrl_r-c")
        time.sleep(2)
        vm.refused("pidof arecord")
        # Панель голоса открывается поверх браузера.
        vm.run("(sh /tmp/say &)")
        vm.monitor("sendkey ctrl_r")
        time.sleep(2)
        assert vm.run("pidof arecord")[0] == 0, "правый Ctrl не включил микрофон поверх браузера"
        vm.monitor("screendump /work/voice.ppm")
        # Второго нажатия нет: конец фразы служба слышит сама и закрывает микрофон.
        vm.ok("(for i in $(seq 60); do pidof arecord > /dev/null || exit 0; sleep 0.2; done; exit 1)")
        time.sleep(20)
        # Кнопки по названиям: обычные сразу, важные только после «Разрешить».
        listed = ask("Что можно нажать?")
        assert "Новости" in listed and "Найти" in listed, listed
        said = ask("Нажми новости")
        assert "Готово. Нажато" in said, said
        wait_for("/followed", 10)
        said = ask("Введи в поле тема: привет")
        assert "Готово. Текст введён" in said, said
        wait_for("/typed?" + urllib.parse.quote("привет"), 10)
        said = alone(vm, "Нажми найти")
        assert "Готово. Нажато" in said, said
        wait_for("/pressed", 10)
        delete = "agos-ask 'Нажми удалить письмо'"
        said = request(vm, delete, "esc", "press")
        assert "Не сделано. Человек отказал" in said and "/deleted" not in seen, said
        said = request(vm, delete, "ctrl-ret")
        assert "Готово. Нажато" in said, said
        wait_for("/deleted", 10)
        # «Удалить» в заголовке найденной статьи это не кнопка: вопроса нет.
        said = inside("Открой первый результат")
        assert "Готово. Нажато" in said, said
        wait_for("/first", 10)
        # Поиск в открытом браузере встаёт новой вкладкой, а не ответом ИИ.
        said = inside("Найди рецепт плова")
        assert "Готово. Открываю google.com" in said, said
        time.sleep(8)
        vm.monitor("screendump /work/search.ppm")
        said = inside("Закрой вкладку")
        assert "Готово. Вкладка закрыта" in said, said
        time.sleep(3)
        said = inside("Найди на странице середина")
        assert "Готово. Ищу здесь" in said, said
        wait_for("/scrolled1", 15)
        said = ask("Прокрути вниз")
        assert "Готово" in said, said
        wait_for("/scrolled2", 15)
        vm.monitor("screendump /work/scrolled.ppm")
    finally:
        server.shutdown()
        # Почему нажатие ждало или не состоялось.
        print(vm.run("grep руки: /run/user/1000/desktop.log")[1])

    said = alone(vm, "Напомни через минуту выключить плиту")
    assert "Готово. Зазвонит" in said, said
    for _ in range(40):
        if vm.run("pidof aplay")[0] == 0:
            break
        time.sleep(2)
    else:
        raise AssertionError("будильник не зазвонил: " + vm.run("ls -l /var/agos/alarms; cat /proc/asound/cards")[1])
    vm.monitor("screendump /work/alarm.ppm")
    said = alone(vm, "Закрой браузер")
    assert "Готово. Закрыто" in said, said
    time.sleep(5)
    vm.refused("pgrep -o firefox-esr")
    vm.ok("pkill aplay")
    vm.refused("su -s /bin/sh agos -c agos-log | grep -i плиту")


def programs(vm: Machine) -> None:
    """Программа Linux ставится в систему, терминал открывается, root только с паролем (ADR 0037)."""
    seat = "su -s /bin/sh agos -c 'XDG_RUNTIME_DIR=/run/user/1000 WAYLAND_DISPLAY=wayland-0 HOME=/home/agos {}'"
    print(vm.ok("agos-program add galculator", 900))
    vm.ok("test -x /var/agos/ubuntu/root/usr/bin/galculator")
    vm.refused("test -e /usr/bin/galculator")
    vm.refused("su -s /bin/sh agos -c 'doas -n id'")
    vm.ok("grep '^agos:[$]6' /etc/shadow")
    for command, window in (("agos-terminal", "foot"), ("agos-programs", "agos-programs"), ("agos-ubuntu run galculator", "galculator")):
        vm.ok(seat.format(f"{command} > /run/user/1000/{window}.log 2>&1 &"))
        time.sleep(8)
        vm.ok(f"pidof {window}")
        vm.monitor(f"screendump /work/{command.split()[-1].removeprefix('agos-')}.ppm")
        vm.ok(f"pkill -x {window}")


def first_run() -> None:
    with Machine("первый запуск, копия A") as vm:
        vm.expect("Новый пароль:", 120)
        time.sleep(3)  # клавиатура USB появляется чуть позже диска
        vm.keys(PASSWORD)
        vm.expect("Повторите пароль:", 10)
        vm.keys(PASSWORD)
        vm.expect("Запускаю", 300)
        vm.expect("login:", 180)
        vm.send("root\n")
        vm.expect("Password:", 20)
        vm.send("\n")
        vm.expect("incorrect", 20)
        vm.login()
        check_layout(vm, "/dev/sda2")
        for path in ("/usr/x", "/bin/x", "/x"):
            vm.refused(f"touch /run/agos-base{path}")
            vm.refused(f"su -s /bin/sh agos -c 'touch {path}'")

        luks = vm.ok("cryptsetup luksDump /dev/sda5")
        assert "Version:       \t2" in luks and "argon2id" in luks and "aes-xts-plain64" in luks, luks
        limit = vm.ok("btrfs qgroup show --raw -r /var/agos/models")
        assert str(60 << 30) in limit, f"нет предела для моделей:\n{limit}"
        size = int(vm.ok("df -kP /home | awk 'NR==2 {print $2}'"))
        assert size > 20 << 20, f"раздел данных меньше ожидаемого: {size} КиБ"

        vm.ok(f"echo {MARKER} > /home/agos/note; echo {MARKER} > /var/agos/note; echo {MARKER} > /etc/agos/note; sync")
        vm.ok("test -s /etc/machine-id -o -s /var/lib/dbus/machine-id")

        # Встроенная клавиатура ноутбука Марса (ASUS, 0b05:1869) и клавиатура USB.
        assert "hid-asus" in vm.ok("modprobe -n -v hid:b0003g0001v00000B05p00001869"), "нет драйвера клавиатуры ASUS"
        assert "QEMU USB Keyboard" in vm.ok("cat /proc/bus/input/devices"), "нет клавиатуры USB"
        for dev in ("vda", "vda1", "vda2"):
            assert vm.ok(f"cat /sys/class/block/{dev}/ro") == "1\n", f"{dev} открыт на запись"
        vm.refused("dd if=/dev/zero of=/dev/vda bs=512 count=1 conv=fsync")
        assert "ro" in mounts(vm)["/sys/firmware/efi/efivars"][3].split(","), "настройки прошивки открыты на запись"

        vm.ok("(cd /var/agos/models && sha256sum -c /usr/share/agos/models.sha256)")
        time.sleep(20)
        print(vm.run("rc-status -a; ps -o user,args; dmesg | tail -n 40; cat /run/user/1000/desktop.log")[1])
        dictation(vm)
        vm.monitor("screendump /work/screen.ppm")
        assistant(vm)
        rights(vm)
        desktop(vm)
        file_manager(vm)
        agents(vm)
        browser(vm)
        openers(vm)
        speech(vm)
        hands(vm)
        programs(vm)
        assert "crashed" not in vm.run("rc-status --crashed")[1], "служба упала"
        vm.ok("pidof agos-shell quickshell")
        vm.ok("pidof Hyprland")
        vm.refused("test -e /run/user/1000/no-gpu")
        boot_ok(vm)
        vm.poweroff()
    check_entries("agos-a+1", "agos-b+1")


def broken_a() -> None:
    with DISK.open("r+b") as f:
        f.seek(SLOT_A)
        f.write(bytes(4 * MIB))
    with Machine("копия A испорчена") as vm:
        vm.expect("Эта копия системы повреждена", 120)
        vm.expect("запустит другую", 5)
        vm.wait(30)
    check_entries("agos-a+0-1", "agos-b+1")


def slow_stick(vm: Machine) -> None:
    """Прошивка прочитала ядро, а сама система видит флешку только через 15 секунд."""
    vm.expect("Linux version", 60)
    vm.monitor("device_del stick")
    time.sleep(15)
    try:
        vm.expect("[sda]", 1)
    except AssertionError:
        pass
    else:
        raise AssertionError("флешка не исчезла, проверка ничего не проверяет")
    vm.monitor("device_add usb-storage,id=stick,drive=hd,removable=on")


def second_slot() -> None:
    with Machine("сама перешла на копию B, медленная флешка, данные на месте") as vm:
        slow_stick(vm)
        vm.expect("[sda]", 60)
        vm.expect("Пароль:", 120)
        time.sleep(3)
        vm.keys("wrong-pass-3")
        vm.expect("Пароль не подошёл", 30)
        vm.expect("Пароль:", 10)
        vm.keys(PASSWORD)
        vm.expect("Запускаю", 30)
        vm.login()
        check_layout(vm, "/dev/sda3")
        for path in ("/home/agos/note", "/var/agos/note", "/etc/agos/note"):
            assert vm.ok(f"cat {path}") == MARKER + "\n", f"{path} потерян"
        vm.ok("agos-program list | grep '^galculator' && test -x /var/agos/ubuntu/root/usr/bin/galculator")
        boot_ok(vm)
        kept = vm.ok("agos-log проверить; agos-log | wc -l")
        assert "журнал цел" in kept and int(kept.split()[-1]) > 5, f"журнал не пережил перезагрузку: {kept}"
        vm.poweroff()
    check_entries("agos-a+0-1", "agos-b+1")


def main() -> None:
    if not IMAGE.is_file():
        sys.exit("m2-boot: нет build/out/agos.img, сначала: make image")
    if not (OUT / "speech.wav").is_file():
        sys.exit("m2-boot: нет build/out/speech.wav, сначала: tests/speech.sh")
    CONSOLE.unlink(missing_ok=True)
    DISK.unlink(missing_ok=True)
    make_other_disk()
    other, image = file_digest(OTHER), IMAGE.stat().st_mtime_ns
    slot_a, slot_b = slot_digest(IMAGE, SLOT_A), slot_digest(IMAGE, SLOT_B)
    try:
        assert slot_a == slot_b, "копии системы в образе разные"
        first_run_interrupted()
        first_run()
        assert slot_digest(DISK, SLOT_A) == slot_a, "работа изменила копию A"
        # Проба на самой проверке: текст загрузчика лежит открыто, его видно.
        assert contains(DISK, 0, SLOT_A, b"title AgOS B"), "поиск по диску не работает"
        for secret in (MARKER, PASSWORD, "root:$6$"):
            assert not contains(DISK, 0, DISK.stat().st_size, secret.encode()), f"«{secret}» лежит на диске открыто"
        broken_a()
        second_slot()
        assert slot_digest(DISK, SLOT_B) == slot_b, "работа изменила копию B"
        assert file_digest(OTHER) == other, "чужой диск изменился"
        assert IMAGE.stat().st_mtime_ns == image, "проверка изменила сам образ"
    except (AssertionError, subprocess.TimeoutExpired, OSError) as e:
        if CONSOLE.is_file():
            print(CONSOLE.read_text(encoding="utf-8")[-6000:], file=sys.stderr)
        sys.exit(f"m2-boot: {e}")
    print("m2-boot: хорошо. Обе копии запускаются, данные зашифрованы и целы, чужой диск не изменился")


if __name__ == "__main__":
    main()
