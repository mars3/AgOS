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


def first_run() -> None:
    with Machine("первый запуск, быстрый диск", AGOS_MEMORY="8192", AGOS_CPUS="4") as vm:
        vm.expect("Новый пароль:", 120)
        time.sleep(3)
        vm.keys(PASSWORD)
        vm.expect("Повторите пароль:", 10)
        vm.keys(PASSWORD)
        vm.expect("Запускаю", 300)
        vm.login()
        time.sleep(30)
        vm.poweroff()


def prepare(vm: Machine, port: int) -> None:
    vm.ok(f"wget -q -O /tmp/agos-speed http://10.0.2.2:{port}/agos-speed && chmod 755 /tmp/agos-speed")
    vm.ok("echo 'export XDG_RUNTIME_DIR=/run/user/1000 HOME=/home/agos WAYLAND_DISPLAY=wayland-0; cd; exec /tmp/agos-speed open \"$@\"' > /tmp/open")


def open_app(vm: Machine, title: str, app: str) -> None:
    command, process = APPS[app]
    out = vm.run(f"su -s /bin/sh agos /tmp/open {app} {command}", 200)[1]
    print(f"{title}: " + " ".join(line for line in out.splitlines() if "SPEED" in line or "agos-speed" in line), flush=True)
    vm.run(f"pkill -f {process}; sleep 3; pkill -9 -f {process}; sleep 1")


def forget(vm: Machine) -> None:
    vm.ok("sync; echo 3 > /proc/sys/vm/drop_caches")


def measure() -> None:
    site = OUT / "speed"
    site.mkdir(exist_ok=True)
    shutil.copy(TOOL, site / "agos-speed")
    server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), functools.partial(http.server.SimpleHTTPRequestHandler, directory=str(site)))
    threading.Thread(target=server.serve_forever, daemon=True).start()
    with Machine("диск как дешёвая флешка", AGOS_MEMORY="8192", AGOS_CPUS="4", AGOS_SLOW="1") as vm:
        vm.expect("Пароль:", 240)
        time.sleep(3)
        vm.keys(PASSWORD)
        vm.expect("Запускаю", 60)
        began = time.time()
        vm.login()
        print(f"вход через {time.time() - began:.0f} с после пароля")
        prepare(vm, server.server_port)
        print(vm.run("mount | grep squashfs; cat /sys/block/sda/queue/scheduler /sys/block/sda/queue/read_ahead_kb; pidof labwc agos-shell; dmesg | grep -i -e squashfs -e decomp; free -m")[1])
        vm.run("for i in $(seq 60); do pidof agos-shell > /dev/null && break; sleep 1; done")
        # Человек открывает программу сразу, как увидел экран: модель ещё читается.
        open_app(vm, "сразу после запуска", "agos-browser")
        open_app(vm, "сразу после запуска", "agos-files")
        for _ in range(150):
            if vm.run("su -s /bin/sh agos -c 'agos-ask '")[0] == 0:
                break
            time.sleep(2)
        print("модель готова:", vm.run("cat /proc/uptime")[1].strip(), flush=True)
        time.sleep(10)
        for app in APPS:
            forget(vm)
            open_app(vm, "с диска", app)
            print(vm.run("/tmp/agos-speed cached /usr /lib /bin | head -30")[1], flush=True)
            open_app(vm, "из памяти", app)
        vm.poweroff()


def main() -> None:
    if not IMAGE.is_file():
        sys.exit("speed-boot: нет build/out/agos.img, сначала: make image")
    DISK.unlink(missing_ok=True)
    make_other_disk()
    try:
        first_run()
        measure()
    except AssertionError as e:
        sys.exit(f"speed-boot: {e}")


if __name__ == "__main__":
    main()
