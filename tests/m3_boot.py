#!/usr/bin/env python3
"""Веха M3 в QEMU: счётчик попыток, безопасный режим и возврат из него.

Продолжает tests/m2_boot.py на том же диске: копия A испорчена, работает B.
"""

from __future__ import annotations

import os
import signal
import subprocess
import sys
import time

from m2_boot import CONSOLE, DISK, MARKER, PASSWORD, Machine, check_entries


def unlock(vm: Machine) -> None:
    vm.expect("Пароль:", 120)
    time.sleep(3)  # клавиатура USB появляется чуть позже диска
    vm.keys(PASSWORD)
    vm.expect("Запускаю", 30)


def cut_power(vm: Machine) -> None:
    os.killpg(vm.proc.pid, signal.SIGKILL)


def off_at_password() -> None:
    with Machine("выключили на вопросе о пароле: это не сбой") as vm:
        vm.expect("Пароль:", 120)
        time.sleep(3)
        cut_power(vm)
    check_entries("agos-a+0-1", "agos-b+1")


def crash_b() -> None:
    with Machine("копия B не дошла до рабочего экрана") as vm:
        unlock(vm)
        vm.expect("login:", 180)
        cut_power(vm)
    check_entries("agos-a+0-1", "agos-b+0-1")


def safe_mode() -> None:
    with Machine("две неудачи подряд, безопасный режим") as vm:
        vm.expect("Безопасный режим", 120)
        unlock(vm)
        vm.login()
        assert "agos.safe=1" in vm.ok("cat /proc/cmdline")
        time.sleep(15)
        print(vm.run("rc-status -a; ps -o user,args; cat /run/user/1000/desktop.log")[1])
        for name in ("agos-llm", "agos-agent", "agos-cloud", "agos-stt", "agos-voice", "llama-server"):
            vm.refused(f"pidof {name}")
        vm.ok("pidof agos-shell quickshell")
        vm.ok("rc-service networkmanager status")
        assert vm.ok("cat /home/agos/note") == MARKER + "\n", "данные не видны"
        vm.refused("test -e /etc/agos/note")
        vm.ok("test -e /var/agos/etc-upper/agos/note")
        vm.ok("touch /etc/agos/safe-only")
        vm.refused("test -e /usr/bin/galculator")
        vm.refused("touch /usr/x")
        vm.refused("test -e /run/agos-base")
        for dev in ("vda", "vda1", "vda2"):
            assert vm.ok(f"cat /sys/class/block/{dev}/ro") == "1\n", f"{dev} открыт на запись"
        vm.monitor("screendump /work/safe.ppm")
        # Паника ядра сама перезагружает компьютер: в QEMU это конец запуска.
        vm.send("sync; echo c > /proc/sysrq-trigger\n")
        vm.wait(60)
    check_entries("agos-a+0-1", "agos-b+0-1")


def back_to_b() -> None:
    with Machine("человек сам выбрал копию B, она снова рабочая") as vm:
        # Без попыток обе копии стоят ниже безопасного режима: сначала A, потом B.
        vm.expect("AgOS B", 60)
        for _ in range(2):
            vm.monitor("sendkey down")
            time.sleep(0.5)
        vm.monitor("sendkey ret")
        unlock(vm)
        vm.login()
        assert "agos.safe" not in vm.ok("cat /proc/cmdline")
        assert vm.ok("cat /etc/agos/note") == MARKER + "\n", "свои настройки не вернулись"
        vm.refused("test -e /etc/agos/safe-only")
        vm.ok("test -x /usr/bin/galculator")
        # Выключение с работающего экрана раньше отметки — тоже удачная загрузка.
        vm.ok("for i in $(seq 50); do pidof agos-shell && pidof Hyprland labwc && break; sleep 1; done; pidof agos-shell")
        vm.refused("test -e /run/agos-boot-ok")
        vm.poweroff()
    check_entries("agos-a+0-1", "agos-b+1")


def main() -> None:
    if not DISK.is_file():
        sys.exit("m3-boot: нет build/out/disk.img, сначала: make m2-check")
    try:
        check_entries("agos-a+0-1", "agos-b+1")
        off_at_password()
        crash_b()
        safe_mode()
        back_to_b()
    except (AssertionError, subprocess.SubprocessError, OSError) as e:
        print(CONSOLE.read_text(encoding="utf-8")[-6000:], file=sys.stderr)
        sys.exit(f"m3-boot: {e}")
    print("m3-boot: хорошо. Сбои уводят в безопасный режим, рабочая копия возвращается")


if __name__ == "__main__":
    main()
