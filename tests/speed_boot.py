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
        # Главный поток браузера от запуска до glxtest: чего он ждёт.
        vm.ok("P=$(grep -m1 'execve(\"/usr/lib/firefox-esr/firefox-esr' /tmp/trace | cut -d' ' -f1); grep \"^$P \" /tmp/trace > /tmp/main; wc -l /tmp/main")
        print(vm.run("grep -n -E 'connect|socket\\(|poll|sendmsg|recvmsg|glxtest|dbus|portal' /tmp/main | grep -v Unavail | cut -c1-420 | head -90", 60)[1], flush=True)
        run = "/usr/bin/agos-browser"
        for name, change in (
            ("без дерева доступности", "s/^a11y=.*/a11y=/"),
            ("без MOZ_DBUS_REMOTE", "s/ --setenv MOZ_DBUS_REMOTE 1//"),
            ("без прокси Wayland", "s/--clearenv/--clearenv --setenv MOZ_DISABLE_WAYLAND_PROXY 1/"),
            ("без порталов", "s/--clearenv/--clearenv --setenv GTK_USE_PORTAL 0 --setenv GDK_DEBUG no-portals --setenv ADW_DISABLE_PORTAL 1/"),
        ):
            vm.ok(f"sed '{change}' {run} > /home/variant; chmod 755 /home/variant")
            APPS["agos-browser"] = ("/home/variant", "firefox")
            open_app(vm, name, "agos-browser")
        APPS["agos-browser"] = ("agos-browser", "firefox")
        vm.ok("for f in agos-yield agos-warm; do wget -q -O /home/$f http://10.0.2.2:%d/$f; done; chmod 755 /home/agos-*" % PORT)
        vm.run("rc-service agos-llm stop; sleep 2")
        forget(vm)
        vm.run("(ionice -c 3 /home/agos-yield /usr/libexec/agos-llm > /tmp/llm.log 2>&1 &) ; sleep 3")
        for app in APPS:
            open_app(vm, "модель уступает", app)
        began = time.time()
        for _ in range(150):
            if vm.run("su -s /bin/sh agos -c 'agos-ask '")[0] == 0:
                break
            time.sleep(2)
        print(f"модель дочиталась ещё через {time.time() - began:.0f} с", flush=True)
        forget(vm)
        vm.ok("(find /usr/lib/firefox-esr -type f -size +100k; for f in /usr/lib/firefox-esr/libxul.so /usr/libexec/agos/rustyfiles /usr/bin/mousepad /usr/bin/mpv; do ldd $f | sed -n 's/.*=> \\([^ ]*\\) .*/\\1/p'; done; ls /usr/lib/libgallium* /usr/lib/libvulkan_*.so /usr/lib/libLLVM* /usr/share/icu/*/*.dat /usr/libexec/agos/rustyfiles; find /usr/lib/agos-genoffice -type f -size +100k) | awk '!a[$0]++' > /tmp/list; wc -l /tmp/list")
        print(vm.run("time /home/agos-warm /tmp/list", 200)[1], flush=True)
        for app in APPS:
            open_app(vm, "после прогрева", app)
        vm.poweroff()


def main() -> None:
    if not IMAGE.is_file():
        sys.exit("speed-boot: нет build/out/agos.img, сначала: make image")
    DISK.unlink(missing_ok=True)
    make_other_disk()
    site = OUT / "speed"
    site.mkdir(exist_ok=True)
    shutil.copy(TOOL, site / "agos-speed")
    for name in ("agos-yield", "agos-warm"):
        shutil.copy(ROOT / "agent/target/x86_64-unknown-linux-musl/release" / name, site / name)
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
