#!/usr/bin/env python3
"""Как быстро открываются программы, если система на медленной флешке (ADR 0035).

Диск виртуальной машины замедлен до дешёвой флешки USB 2.0: 25 МБ/с и 1500 чтений в секунду, запись 8 МБ/с.
Видеокарты в машине нет, рисует процессор, поэтому сравнивать цифры можно только между собой.
"""

from __future__ import annotations

import functools
import http.server
import os
import re
import shutil
import sys
import threading
import time

from m2_boot import DISK, IMAGE, OUT, PASSWORD, ROOT, Machine, make_other_disk

TOOL = ROOT / "tests/speed/target/x86_64-unknown-linux-musl/release/agos-speed"
APPS = {
    "agos-browser": "firefox",
    "agos-files": "rustyfiles",
    "agos-editor": "mousepad",
    "agos-office": "agos-genoffice",
    "agos-agents": "agos-agents",
}
# Секунды до окна, с запасом на чужую машину: сразу после запуска и когда всё прочитано в память.
EARLY = 25
LATE = {"agos-browser": 5, "agos-files": 2, "agos-editor": 2, "agos-office": 5, "agos-agents": 2}


def first_run() -> None:
    server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), functools.partial(http.server.SimpleHTTPRequestHandler, directory=str(TOOL.parent)))
    threading.Thread(target=server.serve_forever, daemon=True).start()
    with Machine("первый запуск, быстрый диск", AGOS_MEMORY="8192", AGOS_CPUS="4") as vm:
        vm.expect("Новый пароль:", 120)
        time.sleep(3)
        vm.keys(PASSWORD)
        vm.expect("Повторите пароль:", 10)
        vm.keys(PASSWORD)
        vm.expect("Запускаю", 300)
        vm.login()
        time.sleep(30)
        vm.ok(f"wget -q -O /home/agos-speed http://10.0.2.2:{server.server_port}/agos-speed && chmod 755 /home/agos-speed && sync")
        if os.environ.get("AGOS_TRY") == "1":
            url = f"http://10.0.2.2:{server.server_port}"
            vm.ok(f"cd /home && for f in agos-yield agos-warm agos-warm-list init-llm init-stt init-warm; do wget -q -O $f {url}/$f || break; done; chmod 755 agos-*; ls -l /home")
            vm.ok("sh /home/agos-warm-list > /home/warm; wc -l /home/warm; grep -c libxul /home/warm")
            vm.ok("for s in llm stt warm; do sed 's,/usr/libexec/agos-yield,/home/agos-yield,; s,/usr/libexec/agos-warm,/home/agos-warm,; s,/usr/share/agos/warm,/home/warm,' /home/init-$s > /etc/init.d/agos-$s; chmod 755 /etc/init.d/agos-$s; done; rc-update add agos-warm default")
            vm.ok("printf '%s\\n' '127.0.0.1 agos localhost localhost.localdomain' '::1 agos localhost localhost.localdomain' > /etc/hosts; sync")
        vm.poweroff()
    server.shutdown()


def open_app(vm: Machine, title: str, app: str) -> float:
    """Секунды от запуска до окна."""
    out = vm.run(f"su -s /bin/sh agos /tmp/open {app} {app}", 200)[1]
    said = " ".join(line for line in out.splitlines() if "SPEED" in line or "agos-speed" in line)
    print(f"{title}: {said}", flush=True)
    vm.run(f"pkill -f {APPS[app]}; sleep 3; pkill -9 -f {APPS[app]}; sleep 1")
    found = re.search(r"окно (\d+) мс", said)
    assert found, f"{app}: окно не появилось"
    return int(found[1]) / 1000


def measure() -> list[str]:
    slow = []
    with Machine("диск как дешёвая флешка", AGOS_MEMORY="8192", AGOS_CPUS="4", AGOS_SLOW="1") as vm:
        vm.expect("Пароль:", 240)
        time.sleep(3)
        vm.keys(PASSWORD)
        vm.expect("Запускаю", 60)
        vm.login()
        vm.ok("echo 'export XDG_RUNTIME_DIR=/run/user/1000 HOME=/home/agos WAYLAND_DISPLAY=wayland-0; cd; exec /home/agos-speed open \"$@\"' > /tmp/open")
        vm.run("for i in $(seq 60); do pidof agos-shell > /dev/null && break; sleep 1; done")
        # Человек нажал на браузер, как только увидел экран, а модель ещё читается.
        if (took := open_app(vm, "сразу после запуска", "agos-browser")) > EARLY:
            slow.append(f"браузер сразу после запуска: {took:.1f} с")
        for what, check in (("программы в памяти", "grep -q 'в памяти' /var/log/agos-warm.log"), ("модель готова", "su -s /bin/sh agos -c 'agos-ask '")):
            code, _ = vm.run(f"for i in $(seq 100); do {check} > /dev/null 2>&1 && break; sleep 2; done; {check} > /dev/null 2>&1", 240)
            print(f"{what}, код {code}, с включения:", vm.run("cut -d' ' -f1 /proc/uptime")[1].strip(), flush=True)
            if code:
                slow.append(f"не дождались: {what}")
        print(vm.run("cat /var/log/agos-warm.log; free -m; cat /etc/hosts")[1], flush=True)
        for app, limit in LATE.items():
            if (took := open_app(vm, "когда всё готово", app)) > limit:
                slow.append(f"{app}: {took:.1f} с вместо {limit}")
        if os.environ.get("AGOS_TRY") == "1":
            vm.ok("sync; echo 3 > /proc/sys/vm/drop_caches; sort /home/warm > /tmp/warm")
            for app in APPS:
                open_app(vm, "после очистки памяти", app)
            print(vm.run("/home/agos-speed cached /usr /etc > /tmp/c; awk 'NR==FNR{a[$0]=1;next} !($NF in a)' /tmp/warm /tmp/c | sort -rn | head -70; echo; du -cLk $(grep ^/usr/lib/agos-genoffice /tmp/warm) | tail -1; du -cLk $(grep ^/ /tmp/warm) | tail -1; rc-status default", 120)[1], flush=True)
        vm.poweroff()
    return slow


def main() -> None:
    if not IMAGE.is_file():
        sys.exit("speed-boot: нет build/out/agos.img, сначала: make image")
    DISK.unlink(missing_ok=True)
    make_other_disk()
    try:
        first_run()
        slow = measure()
    except AssertionError as e:
        sys.exit(f"speed-boot: {e}")
    if slow:
        sys.exit("speed-boot: медленно\n" + "\n".join(slow))
    print("speed-boot: хорошо. Программы открываются быстро и с медленной флешки")


if __name__ == "__main__":
    main()
