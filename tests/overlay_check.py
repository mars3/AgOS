#!/usr/bin/env python3
"""Быстрые приёмочные тесты без QEMU (ADR 0049). По образцу теста в оверлее из Gleam OS.

Поверх готового корня кладётся overlayfs, в нём запускаются настоящие службы прав своими
сценариями из /etc/init.d, каждая под своим пользователем. Проверки записаны словами в
tests/acceptance/*.md. Корень не меняется: всё написанное остаётся в tmpfs и пропадает.

Корень берётся из --root, иначе оставшийся от make image, иначе маленький (overlay_root.py).
Нужен root. Загрузку, обновление, откат и экран это не проверяет: для них QEMU.
"""

from __future__ import annotations

import argparse
import contextlib
import json
import os
import re
import select
import shutil
import signal
import socket
import subprocess
import sys
import tempfile
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "tests"))
sys.dont_write_bytecode = True
import overlay_root  # noqa: E402

IMAGE_ROOT = ROOT / ".build/alpine/work/rootfs"
SCENARIOS = ROOT / "tests/acceptance"
# Сценарий OpenRC выполняется здесь, а не внутри корня: в маленьком корне нет оболочки.
# checkpath делает то же, что в OpenRC, но внутри корня; остальное железо не трогается.
SHIM = r"""
set -e
root=$1
checkpath() {
	mode= owner=
	while [ $# -gt 1 ]; do
		case "$1" in -d) shift ;; -m) mode=$2; shift 2 ;; -o) owner=$2; shift 2 ;; *) exit 3 ;; esac
	done
	mkdir -p "$root$1"
	if [ -n "$owner" ]; then
		uid=$(awk -F: -v n="${owner%:*}" '$1 == n { print $3 }' "$root/etc/passwd")
		gid=$(awk -F: -v n="${owner#*:}" '$1 == n { print $3 }' "$root/etc/group")
		[ -n "$uid" ] && [ -n "$gid" ] || exit 4
		chown "$uid:$gid" "$root$1"
	fi
	[ -z "$mode" ] || chmod "$mode" "$root$1"
}
# Сценарии меняют хозяина у яркости в /sys и грузят модули: здесь этого нет.
chown_real=$(command -v chown)
chown() { case "$*" in */sys/*) : ;; *) "$chown_real" "$@" ;; esac; }
modprobe() { :; }
. "$root/etc/init.d/$2"
if command -v start_pre >/dev/null; then start_pre; fi
printf '%s\n' "$command"
"""


def run(*command: str) -> None:
    subprocess.run(command, check=True)


class System:
    """Корень под оверлеем с запущенными службами. Живёт один сценарий."""

    def __init__(self, lower: Path, scratch: Path) -> None:
        self.lower = lower
        self.scratch = scratch
        self.root = scratch / "root"
        self.processes: dict[str, subprocess.Popen] = {}
        self.sockets: list[socket.socket] = []

    def __enter__(self) -> System:
        try:
            return self.boot()
        except BaseException:
            self.__exit__()
            raise

    def boot(self) -> System:
        run("mount", "-t", "tmpfs", "tmpfs", str(self.scratch))
        for folder in ("upper", "work", "root", "logs"):
            (self.scratch / folder).mkdir()
        run("mount", "-t", "overlay", "overlay", "-o",
            f"lowerdir={self.lower},upperdir={self.scratch}/upper,workdir={self.scratch}/work", str(self.root))
        run("mount", "-t", "tmpfs", "-o", "mode=0755", "run", str(self.root / "run"))
        run("mount", "--rbind", "/dev", str(self.root / "dev"))
        run("mount", "-t", "proc", "proc", str(self.root / "proc"))
        (self.root / "var/agos").mkdir(parents=True, exist_ok=True)
        passwd = (self.root / "etc/passwd").read_text().splitlines()
        self.users = {line.split(":")[0]: (int(line.split(":")[2]), int(line.split(":")[3])) for line in passwd}
        for name, wait in (("agos-journal", "journal"), ("agos-tools", "tools"), ("agos-broker", "broker"), ("agos-agent", "mcp")):
            self.start(name)
            self.wait_socket(f"run/agos/{wait}.sock", name)
        self.wait_socket("run/agos/trust.sock", "agos-broker")
        self.trust = self.connect("agos-trust", "run/agos/trust.sock")
        self.cards = self.trust.makefile("r", encoding="utf-8")
        return self

    def __exit__(self, *_: object) -> None:
        for s in self.sockets:
            s.close()
        for process in self.processes.values():
            process.kill()
            process.wait()
        for point in (self.root / "proc", self.root / "dev", self.root / "run", self.root, self.scratch):
            subprocess.run(["umount", "-R", "-l", str(point)], check=False)

    def start(self, name: str) -> None:
        shim = subprocess.run(["sh", "-c", SHIM, "start_pre", str(self.root), name], capture_output=True, text=True)
        if shim.returncode:
            raise AssertionError(f"{name}: start_pre не прошёл: {shim.stderr}")
        command = shim.stdout.strip().splitlines()[-1]
        log = (self.scratch / "logs" / name).open("w")
        self.processes[name] = subprocess.Popen(["chroot", str(self.root), command], stdout=log, stderr=log)

    def stop(self, name: str) -> None:
        self.processes[name].kill()
        self.processes[name].wait()

    def log(self, name: str) -> str:
        return (self.scratch / "logs" / name).read_text(errors="replace")

    def wait_socket(self, rel: str, name: str) -> None:
        deadline = time.monotonic() + 10
        while not (self.root / rel).is_socket():
            if self.processes[name].poll() is not None or time.monotonic() > deadline:
                raise AssertionError(f"{name} не открыл {rel}: {self.log(name)}")
            time.sleep(0.01)

    @contextlib.contextmanager
    def as_user(self, name: str):
        """Права пользователя из корня. Ядро запоминает их при подключении к сокету."""
        uid, gid = self.users[name]
        groups = os.getgroups()
        os.setgroups([])
        os.setegid(gid)
        os.seteuid(uid)
        try:
            yield
        finally:
            os.seteuid(0)
            os.setegid(0)
            os.setgroups(groups)

    def connect(self, user: str, rel: str) -> socket.socket:
        s = socket.socket(socket.AF_UNIX)
        s.settimeout(10)
        with self.as_user(user):
            s.connect(str(self.root / rel))
        self.sockets.append(s)
        return s

    def journal(self) -> list[dict]:
        path = self.root / "var/agos/journal/journal.jsonl"
        return [json.loads(line) for line in path.read_text().splitlines()] if path.exists() else []


def quoted(text: str) -> list[str]:
    return [a or b for a, b in re.findall(r"«([^»]*)»|`([^`]*)`", text)]


class Scenario:
    """Выполняет строки сценария по порядку: одни делают, другие доказывают."""

    def __init__(self, system: System) -> None:
        self.system = system
        self.call: socket.socket | None = None
        self.answer = ""
        self.card: dict | None = None
        self.seen: set[int] = set()

    def next_card(self) -> dict:
        deadline = time.monotonic() + 10
        while time.monotonic() < deadline:
            if not select.select([self.system.trust], [], [], 0.2)[0]:
                continue
            card = json.loads(self.system.cards.readline())
            if card and card["id"] not in self.seen:
                self.seen.add(card["id"])
                return card
        raise AssertionError("на экране доверия не появился вопрос")

    def reply(self) -> str:
        assert self.call, "сначала нужен шаг с вызовом"
        line = self.call.makefile("r", encoding="utf-8").readline()
        said = json.loads(line)["result"]
        self.answer = said["content"][0]["text"]
        self.failed = said["isError"]
        self.call = None
        return self.answer

    def call_tool(self, name: str, value: str | None) -> None:
        arguments = {}
        if value is not None:
            key = {"create_note": "text", "set_volume": "percent", "set_brightness": "percent"}[name]
            arguments[key] = value
        meta = {"io.modelcontextprotocol/protocolVersion": "2026-07-28", "io.modelcontextprotocol/clientCapabilities": {},
                "io.modelcontextprotocol/clientInfo": {"name": "приёмка", "version": "1"}}
        self.call = self.system.connect("agos", "run/agos/mcp.sock")
        request = {"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {"name": name, "arguments": arguments, "_meta": meta}}
        self.call.sendall((json.dumps(request) + "\n").encode())

    def answered(self) -> str:
        return self.answer if not self.call else self.reply()

    def files(self, folder: str) -> list[Path]:
        return [p for p in (self.system.root / folder.lstrip("/")).iterdir() if p.is_file()]

    def step(self, line: str) -> None:
        system = self.system
        args = quoted(line)
        if m := re.fullmatch(r"программа вызывает `(\w+)`( с «.*»)?", line):
            self.call_tool(m[1], args[1] if m[2] else None)
        elif re.fullmatch(r"человек отвечает «(да|нет)»", line):
            assert self.card, "сначала нужен вопрос на экране доверия"
            system.trust.sendall((json.dumps({"id": self.card["id"], "yes": args[0] == "да"}) + "\n").encode())
        elif re.fullmatch(r"на экране доверия вопрос, где есть «.*»", line):
            self.card = self.next_card()
            assert args[0] in json.dumps(self.card, ensure_ascii=False), self.card
        elif re.fullmatch(r"ответ (содержит|не содержит) «.*»", line):
            said = self.answered()
            assert (args[0] in said) == ("не содержит" not in line), said
        elif re.fullmatch(r"ответ (удачный|отказ)", line):
            said = self.answered()
            assert self.failed == line.endswith("отказ"), said
        elif re.fullmatch(r"в папке `.*` есть файл с «.*»", line):
            assert any(args[1] in p.read_text(errors="replace") for p in self.files(args[0])), f"нет файла с «{args[1]}»"
        elif re.fullmatch(r"в папке `.*` нет файлов", line):
            found = self.files(args[0])
            assert not found, found
        elif re.fullmatch(r"в журнале есть `[\w.]+` с решением `\w+`", line):
            found = [e for e in system.journal() if e.get("tool") == args[0] and e.get("decision") == args[1]]
            assert found, system.journal()
        elif re.fullmatch(r"в журнале нет слов «.*»", line):
            assert args[0] not in (system.root / "var/agos/journal/journal.jsonl").read_text()
        elif re.fullmatch(r"журнал (цел|не цел)", line):
            done = subprocess.run(["chroot", f"--userspec={system.users['agos'][0]}:{system.users['agos'][1]}", str(system.root), "/usr/bin/agos-log", "проверить"], capture_output=True, text=True)
            assert (done.returncode == 0) == ("не цел" not in line), done.stdout + done.stderr
        elif line == "кто-то переписал первую запись журнала":
            path = system.root / "var/agos/journal/journal.jsonl"
            first, _, rest = path.read_text().partition("\n")
            changed = json.loads(first)
            changed["tool"] = "system.info"
            path.write_text(json.dumps(changed, ensure_ascii=False) + "\n" + rest)
        elif re.fullmatch(r"служба `agos-[\w-]+` остановлена", line):
            system.stop(args[0])
        elif re.fullmatch(r"человек не может (открыть|подключиться к) `.*`", line):
            with system.as_user("agos"):
                try:
                    if "открыть" in line:
                        os.listdir(system.root / args[0].lstrip("/"))
                    else:
                        with socket.socket(socket.AF_UNIX) as s:
                            s.connect(str(system.root / args[0].lstrip("/")))
                except PermissionError:
                    return
            raise AssertionError(f"человеку открыто {args[0]}")
        elif re.fullmatch(r"у службы `agos-[\w-]+` свой пользователь и нет прав root", line):
            status = Path(f"/proc/{system.processes[args[0]].pid}/status").read_text()
            assert re.search(rf"^Uid:\s+{system.users[args[0]][0]}\s", status, re.M), status
            assert re.search(r"^CapEff:\s+0+$", status, re.M), status
        else:
            raise AssertionError(f"непонятная строка сценария: {line}")


def read(path: Path) -> tuple[str, str, list[str]]:
    text = path.read_text(encoding="utf-8")
    title = text.splitlines()[0].lstrip("# ")
    where = re.search(r"^Где: (.+)$", text, re.M)
    steps = [line[2:].strip() for line in text.splitlines() if line.startswith("- ")]
    return title, where[1].strip() if where else "оверлей", steps


def inside(root: Path, only: list[str]) -> int:
    failed = 0
    skipped = []
    started = time.monotonic()
    paths = [p for p in sorted(SCENARIOS.glob("*.md")) if p.name != "README.md" and (not only or any(w in p.name for w in only))]
    ran = 0
    for path in paths:
        title, where, steps = read(path)
        if where != "оверлей":
            skipped.append(path.name)
            continue
        ran += 1
        scratch = Path(tempfile.mkdtemp(prefix="agos-ov."))
        system = System(root, scratch)
        line = "запуск служб"
        try:
            with system:
                scenario = Scenario(system)
                for line in steps:
                    scenario.step(line)
            print(f"ок: {title}")
        except (AssertionError, OSError, KeyError, ValueError, subprocess.CalledProcessError) as error:
            failed += 1
            print(f"ОШИБКА: {title} ({path.name}), строка «{line}»: {error}")
        finally:
            scratch.rmdir()
    for name in skipped:
        print(f"пропущен, нужен экран и ВМ: {name}")
    print(f"overlay-check: {ran - failed} из {ran} за {time.monotonic() - started:.1f} с, корень {root}")
    return 1 if failed or not ran else 0


def main() -> None:
    args = argparse.ArgumentParser(description=__doc__)
    args.add_argument("--root", type=Path, help="готовый корень AgOS")
    args.add_argument("--inside", action="store_true", help=argparse.SUPPRESS)
    args.add_argument("only", nargs="*", help="часть имени сценария")
    asked = args.parse_args()
    if os.geteuid() != 0:
        sys.exit("overlay-check: нужен root (sudo make overlay-check)")
    if asked.inside:
        sys.exit(inside(asked.root, asked.only))
    root = asked.root
    if not root:
        root = IMAGE_ROOT if (IMAGE_ROOT / "usr/libexec/agos-broker").exists() else overlay_root.assemble(overlay_root.build())
    # Свои подключения, процессы и сеть: всё запущенное пропадает вместе с этой командой.
    os.execvp("unshare", ["unshare", "--mount", "--propagation", "private", "--pid", "--fork", "--net", "--mount-proc",
                          sys.executable, str(Path(__file__).resolve()), "--inside", "--root", str(root), *asked.only])


if __name__ == "__main__":
    main()
