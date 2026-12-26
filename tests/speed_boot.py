#!/usr/bin/env python3
"""Как быстро открываются приложения, если система на медленной флешке.

Диск виртуальной машины замедлен до дешёвой флешки USB 2.0: 25 МБ/с и 1500 чтений в секунду, запись 8 МБ/с.
Видеокарты в машине нет, рисует процессор, поэтому сравнивать цифры можно только между собой.
"""

from __future__ import annotations

import functools
import http.server
import shutil
import sys
import threading
import time

from m2_boot import DISK, IMAGE, OTHER, OUT, PASSWORD, ROOT, Machine, make_other_disk

TOOL = ROOT / "tests/speed/target/x86_64-unknown-linux-musl/release/agos-speed"
APPS = {
    "agos-browser": ("agos-browser", "firefox"),
    "agos-files": ("agos-files", "rustyfiles"),
    "agos-editor": ("agos-editor", "mousepad"),
    "agos-office": ("agos-office", "agos-genoffice"),
    "agos-agents": ("agos-agents", "agos-agents"),
}


def first_run(port: int) -> None:
    with Machine("первый запуск, быстрый диск", AGOS_MEMORY="8192", AGOS_CPUS="4") as vm:
        vm.expect("Новый пароль:", 120)
        time.sleep(3)
        vm.keys(PASSWORD)
        vm.expect("Повторите пароль:", 10)
        vm.keys(PASSWORD)
        vm.expect("Запускаю", 300)
        vm.login()
        time.sleep(30)
        vm.ok(f"wget -q -O /home/agos-speed http://10.0.2.2:{port}/agos-speed && chmod 755 /home/agos-speed && sync")
        vm.poweroff()


def open_app(vm: Machine, title: str, app: str) -> None:
    command, process = APPS[app]
    out = vm.run(f"su -s /bin/sh agos /tmp/open {app} {command}", 200)[1]
    print(f"{title}: " + " ".join(line for line in out.splitlines() if "SPEED" in line or "agos-speed" in line), flush=True)
    vm.run(f"pkill -f {process}; sleep 3; pkill -9 -f {process}; sleep 1")


def forget(vm: Machine) -> None:
    vm.ok("sync; echo 3 > /proc/sys/vm/drop_caches")


def measure() -> None:
    with Machine("диск как дешёвая флешка", AGOS_MEMORY="8192", AGOS_CPUS="4", AGOS_SLOW="1") as vm:
        vm.expect("Пароль:", 240)
        time.sleep(3)
        vm.keys(PASSWORD)
        vm.expect("Запускаю", 60)
        began = time.time()
        vm.login()
        print(f"вход через {time.time() - began:.0f} с после пароля")
        vm.ok("echo 'export XDG_RUNTIME_DIR=/run/user/1000 HOME=/home/agos WAYLAND_DISPLAY=wayland-0; cd; exec /home/agos-speed open \"$@\"' > /tmp/open")
        print(vm.run("mount | grep squashfs; cat /sys/block/sda/queue/scheduler /sys/block/sda/queue/read_ahead_kb; pidof labwc agos-shell; dmesg | grep -i -e squashfs -e decomp; free -m")[1])
        vm.run("for i in $(seq 60); do pidof agos-shell > /dev/null && break; sleep 1; done")
        for _ in range(150):
            if vm.run("su -s /bin/sh agos -c 'agos-ask '")[0] == 0:
                break
            time.sleep(2)
        print("модель готова:", vm.run("cat /proc/uptime")[1].strip(), flush=True)
        for n in range(3):
            open_app(vm, f"браузер {n}", "agos-browser")
        # Где он ждёт.
        vm.run("(for i in $(seq 60); do echo == $i $(cut -d' ' -f1 /proc/uptime); for t in /proc/[0-9]*/task/*; do case $(cat $t/comm 2>/dev/null) in agos*|su|sh|llama*|kworker*|sleep|cat) continue;; esac; grep -q '^State:.*D' $t/status 2>/dev/null && echo $(cat $t/comm) $(sed 's/+.*//; s/.* //' $t/stack | head -9 | tr '\\n' ' '); done; sleep 0.2; done > /tmp/waits 2>&1 &)")
        open_app(vm, "браузер с пробой", "agos-browser")
        print(vm.run("ps -o pid,args | grep firefox | head -3; cat /tmp/waits | cut -c1-230 | head -150", 60)[1], flush=True)
        # Профиль в памяти: сколько стоят записи на флешку.
        vm.ok("P=/home/agos/.local/share/agos-browser; cp -a $P /tmp/profile && mount --bind /tmp/profile $P")
        for n in range(2):
            open_app(vm, f"профиль в памяти {n}", "agos-browser")
        vm.run("umount /home/agos/.local/share/agos-browser")
        for scheduler in ("mq-deadline", "bfq"):
            vm.run(f"modprobe bfq; echo {scheduler} > /sys/block/sda/queue/scheduler; cat /sys/block/sda/queue/scheduler")
            for nice in ("", "ionice -c 3 "):
                forget(vm)
                vm.run(f"{nice}rc-service agos-llm restart > /dev/null 2>&1; sleep 3; ionice -p $(pidof llama-server)")
                open_app(vm, f"рядом читается модель, {scheduler}, {nice or 'обычно'}", "agos-files")
                open_app(vm, f"рядом читается модель, {scheduler}, {nice or 'обычно'}", "agos-browser")
                began = time.time()
                for _ in range(150):
                    if vm.run("su -s /bin/sh agos -c 'agos-ask '")[0] == 0:
                        break
                    time.sleep(2)
                print(f"модель дочиталась ещё через {time.time() - began:.0f} с", flush=True)
        vm.poweroff()


def main() -> None:
    if not IMAGE.is_file():
        sys.exit("speed-boot: нет build/out/agos.img, сначала: make image")
    DISK.unlink(missing_ok=True)
    make_other_disk()
    site = OUT / "speed"
    site.mkdir(exist_ok=True)
    shutil.copy(TOOL, site / "agos-speed")
    server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), functools.partial(http.server.SimpleHTTPRequestHandler, directory=str(site)))
    threading.Thread(target=server.serve_forever, daemon=True).start()
    try:
        first_run(server.server_port)
        measure()
    except AssertionError as e:
        sys.exit(f"speed-boot: {e}")


if __name__ == "__main__":
    main()
