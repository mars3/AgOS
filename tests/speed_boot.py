#!/usr/bin/env python3
"""Как быстро открываются приложения, если система на медленной флешке.

Диск виртуальной машины замедлен до дешёвой флешки USB 2.0: 25 МБ/с и 1500 чтений в секунду, запись 8 МБ/с.
Видеокарты в машине нет, рисует процессор, поэтому сравнивать цифры можно только между собой.
"""

from __future__ import annotations

import functools
import http.server
import shutil
import subprocess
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
        open_app(vm, "браузер", "agos-browser")
        vm.run(f"cd /tmp && wget -q -O strace.tar http://10.0.2.2:{PORT}/strace.tar && tar xf strace.tar && ls /tmp/st")
        vm.ok("echo 'export XDG_RUNTIME_DIR=/run/user/1000 HOME=/home/agos WAYLAND_DISPLAY=wayland-0 LD_LIBRARY_PATH=/tmp/st; cd; exec /tmp/st/strace -f -tt -T -o /tmp/trace agos-browser' > /tmp/traced; chmod 777 /tmp; rm -f /tmp/trace")
        vm.run("(su -s /bin/sh agos /tmp/traced > /tmp/traced.log 2>&1 &)")
        time.sleep(35)
        vm.run("pkill -f firefox; sleep 2")
        print(vm.run("wc -l /tmp/trace; cat /tmp/traced.log | head -5; grep execve /tmp/trace | grep -v ENOENT | cut -c1-150 | head -40", 60)[1], flush=True)
        print(vm.run("grep -E '<([2-9]|1[0-9])\\.[0-9]+>$' /tmp/trace | cut -c1-260 | head -40", 60)[1], flush=True)
        print(vm.run("grep -E '<9\\.|<10\\.' /tmp/trace | cut -d' ' -f1 | sort -u | head -3 | while read p; do grep -n \"^$p \" /tmp/trace | grep -B 25 -E '<9\\.|<10\\.' | cut -c1-200 | head -60; done", 60)[1], flush=True)
        for title, tune in (
            ("read_expire 30, fifo_batch 1", "echo 30 > /sys/block/sda/queue/iosched/read_expire; echo 1 > /sys/block/sda/queue/iosched/fifo_batch"),
            ("ещё и read_ahead 256", "for q in /sys/block/sda /sys/block/dm-0; do cat $q/queue/read_ahead_kb; echo 256 > $q/queue/read_ahead_kb; done; cat /sys/class/bdi/btrfs*/read_ahead_kb; for q in /sys/class/bdi/btrfs*; do echo 256 > $q/read_ahead_kb; done"),
        ):
            print(vm.run(tune)[1])
            forget(vm)
            vm.run("rc-service agos-llm restart > /dev/null 2>&1; sleep 3")
            open_app(vm, f"рядом читается модель, {title}", "agos-files")
            open_app(vm, f"рядом читается модель, {title}", "agos-browser")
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
    global PORT
    PORT = server.server_port
    tool_sh = f"cd {ROOT} && AGOS_ROOT={ROOT} && . build/common.sh && TOOL=$AGOS_ROOT/.build/alpine && ensure_toolroot $TOOL && tool_sh "
    subprocess.run(["bash", "-c", tool_sh + "'apk add --no-cache strace && mkdir -p /st && cp $(which strace) /st/ && ldd /st/strace | sed -n \"s/.*=> \\(.*\\) (.*/\\1/p\" | grep -v ld-musl | xargs -r -I% cp -L % /st/; tar cf /strace.tar -C / --transform s,^st,st, st || tar cf /strace.tar -C / st'"], check=True)
    shutil.copy(ROOT / ".build/alpine/strace.tar", site / "strace.tar")
    try:
        first_run(server.server_port)
        measure()
    except AssertionError as e:
        sys.exit(f"speed-boot: {e}")


if __name__ == "__main__":
    main()
