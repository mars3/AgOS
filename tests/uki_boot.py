#!/usr/bin/env python3
"""Загрузки UKI в QEMU на дисках из tests/uki_boot.sh (ADR 0072).

Проверяется то, из-за чего UKI убрали из 0.8: systemd-boot должен списывать
попытку и уходить на другую копию. Ещё обновление с флешки и Secure Boot
с тестовым ключом. Запуск: только из tests/uki_boot.sh.
"""

from __future__ import annotations

import codecs
import queue
import re
import shutil
import subprocess
import sys
import threading
import time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import m2_boot  # noqa: E402

WORK = Path(sys.argv[1]).resolve()
CERT = Path(sys.argv[2]).resolve()
OVMF = Path("/usr/share/OVMF")
MIB = 1 << 20
PASSWORD = "agos-test-1"
GUID = "5a6f1c1e-9d7a-4f0e-9a43-6a1f6c0f7a11"
# Machine из m2_boot пишет журнал и говорит с монитором по путям своего модуля.
m2_boot.CONSOLE = WORK / "console.log"
m2_boot.MONITOR = WORK / "monitor.sock"


class Vm(m2_boot.Machine):
    """Тот же разговор с QEMU, что и в m2_boot, но со своим диском и прошивкой."""

    def __init__(self, title: str, disk: Path, *, secure: bool = False, package: bool = False) -> None:
        print(f"uki: {title}", flush=True)
        m2_boot.MONITOR.unlink(missing_ok=True)
        variables = WORK / "vars.fd"
        code = OVMF / ("OVMF_CODE_4M.secboot.fd" if secure else "OVMF_CODE_4M.fd")
        machine = "q35,accel=kvm"
        if secure:
            machine += ",smm=on"
            subprocess.run(
                ["virt-fw-vars", "--input", OVMF / "OVMF_VARS_4M.fd", "--output", variables,
                 "--set-pk", GUID, CERT, "--add-kek", GUID, CERT, "--add-db", GUID, CERT, "--secure-boot"],
                check=True, capture_output=True,
            )
        else:
            shutil.copyfile(OVMF / "OVMF_VARS_4M.fd", variables)
        command = [
            "qemu-system-x86_64", "-machine", machine, "-cpu", "host", "-m", "2048", "-no-reboot",
            "-display", "none", "-serial", "stdio", "-monitor", f"unix:{m2_boot.MONITOR},server,nowait",
            "-drive", f"if=pflash,format=raw,readonly=on,file={code}",
            "-drive", f"if=pflash,format=raw,file={variables}",
            "-drive", f"if=virtio,format=raw,file={disk}",
            "-device", "qemu-xhci", "-device", "usb-kbd",
        ]
        if secure:
            command += ["-global", "driver=cfi.pflash01,property=secure,value=on"]
        if package:
            command += ["-drive", f"if=virtio,format=raw,readonly=on,file={WORK / 'package.img'}"]
        self.proc = subprocess.Popen(
            [str(part) for part in command], start_new_session=True,
            stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
        )
        self.text = ""
        self.mark = 0
        self.decode = codecs.getincrementaldecoder("utf-8")("replace").decode
        self.chunks: queue.Queue[bytes] = queue.Queue()
        self.reader = threading.Thread(target=self.read, daemon=True)
        self.reader.start()

    def cmdline(self) -> str:
        found = re.findall(r"Kernel command line: (.*)", self.text)
        assert found, "ядро не назвало командную строку"
        return found[-1]

    def to_system(self, *, first: bool) -> None:
        """Пароль и до входа: init к этому времени снова списал попытку."""
        if first:
            self.expect("Новый пароль:", 120)
            time.sleep(3)  # клавиатура USB появляется чуть позже диска
            self.keys(PASSWORD)
            self.expect("Повторите пароль:", 30)
            self.keys(PASSWORD)
        else:
            self.expect("Пароль:", 120)
            time.sleep(3)
            self.keys(PASSWORD)
        self.expect("Запускаю", 120)

    def slow(self, command: str) -> str:
        """Как ok, но для записи копии системы: она идёт минутами."""
        code, out = self.run(command, 300)
        assert code == 0, f"«{command}» вернула {code}:\n{out}"
        return out

    def login(self) -> None:
        self.expect("login:", 180)
        self.send("root\n")
        self.expect("Password:", 20)
        self.send(PASSWORD + "\n")
        self.expect("# ", 20)


def fresh(name: str, source: str = "disk.img") -> Path:
    disk = WORK / name
    subprocess.run(["cp", "--sparse=always", WORK / source, disk], check=True)
    return disk


def mtools(*args: object) -> str:
    return subprocess.run([str(a) for a in args], check=True, capture_output=True, text=True).stdout


def entries(disk: Path) -> set[str]:
    listing = mtools("mdir", "-b", "-i", f"{disk}@@{MIB}", "::/loader/entries")
    return {line.rsplit("/", 1)[-1].removesuffix(".conf") for line in listing.split()}


def expect_entries(disk: Path, *names: str) -> None:
    assert entries(disk) == {*names, "agos-safe"}, f"записи загрузчика: {entries(disk)}, ожидались {names}"


def put(disk: Path, source: Path, target: str) -> None:
    mtools("mcopy", "-o", "-i", f"{disk}@@{MIB}", source, f"::/{target}")


def two_failures() -> None:
    disk = fresh("failures.img")
    for first, slot, after in ((True, "a", ("agos-a+0-1", "agos-b+1")), (False, "b", ("agos-a+0-1", "agos-b+0-1"))):
        with Vm(f"копия {slot.upper()} не дошла до рабочего экрана", disk) as vm:
            vm.to_system(first=first)
            vm.login()  # дальше agos-health вернула бы попытку; здесь её нет, это сбой
            assert f"agos.slot={slot}" in vm.cmdline(), vm.cmdline()
        expect_entries(disk, *after)
    with Vm("две неудачи подряд, безопасный режим", disk) as vm:
        vm.expect("Безопасный режим", 120)
        vm.to_system(first=False)
        vm.login()
        assert "agos.safe=1" in vm.cmdline(), vm.cmdline()


def broken_uki() -> None:
    disk = fresh("broken.img")
    put(disk, WORK / "broken.efi", "agos-a/agos.efi")
    with Vm("UKI копии A не доходит до init", disk) as vm:
        vm.expect("Kernel panic", 120)
        vm.wait(60)  # panic=10 перезагружает, с -no-reboot это конец QEMU
    expect_entries(disk, "agos-a+0-1", "agos-b+1")
    with Vm("после паники загрузчик берёт копию B", disk) as vm:
        vm.expect("Новый пароль:", 120)
        assert "agos.slot=b" in vm.cmdline(), vm.cmdline()


def efi_key_does_not_count() -> None:
    """Так было в 0.8: с ключом efi попытка не списывается. Если это вдруг изменится,
    проверка выше перестанет что-либо доказывать."""
    disk = fresh("efi-key.img")
    put(disk, WORK / "broken.efi", "agos-a/agos.efi")
    entry = WORK / "entry.conf"
    entry.write_text("title AgOS A\nsort-key agos-a\nefi /agos-a/agos.efi\n", encoding="utf-8")
    put(disk, entry, "loader/entries/agos-a+1.conf")
    with Vm("для сравнения: запись с ключом efi", disk) as vm:
        vm.expect("Kernel panic", 120)
        vm.wait(60)
    expect_entries(disk, "agos-a+1", "agos-b+1")


def update_from_flash() -> None:
    disk = fresh("update.img")
    with Vm("обновление с флешки в копию B", disk, package=True) as vm:
        vm.to_system(first=True)
        vm.login()
        vm.ok("touch /run/agos-boot-ok")  # в настоящей системе это делает agos-health
        vm.ok("mount -t squashfs -o ro /dev/vdb /media/pkg")
        print(vm.ok("agos-update check"), end="")
        print(vm.slow("agos-update install"), end="")
        vm.ok("sync")
    with Vm("после обновления грузится новая версия", disk) as vm:
        vm.to_system(first=False)
        vm.login()
        line = vm.cmdline()
        assert "agos.slot=b" in line and "agos.test=new" in line, line
    expect_entries(disk, "agos-a+0-1", "agos-b+0-1")


def trial_from_flash() -> None:
    disk = fresh("trial.img")
    with Vm("пробная постановка в копию B", disk, package=True) as vm:
        vm.to_system(first=True)
        vm.login()
        vm.ok("touch /run/agos-boot-ok")
        vm.ok("mount -t squashfs -o ro /dev/vdb /media/pkg")
        print(vm.slow("agos-update try"), end="")
        vm.ok("sync")
    for title, want in (("пробная загрузка новой версии", "agos.slot=b"), ("без keep возвращается прежняя", "agos.slot=a")):
        with Vm(title, disk) as vm:
            vm.to_system(first=False)
            vm.login()
            line = vm.cmdline()
            assert want in line and ("agos.test=new" in line) == (want == "agos.slot=b"), line


def secure_boot() -> None:
    disk = fresh("secure.img", "signed.img")
    with Vm("Secure Boot: подписанный образ грузится", disk, secure=True) as vm:
        vm.to_system(first=True)
        vm.login()
        assert "Secure boot enabled" in vm.text, "ядро не видит Secure Boot"
        vm.ok("mount -t securityfs securityfs /sys/kernel/security 2>/dev/null; true")
        code, out = vm.run("cat /sys/kernel/security/lockdown")
        print(f"uki: lockdown под Secure Boot: {out.strip() if code == 0 else 'нет'}")
    # Неподписанный UKI в копии A: прошивка его не запускает, работать должна B.
    disk = fresh("mixed.img", "signed.img")
    put(disk, WORK / "esp-tree/agos-a/agos.efi", "agos-a/agos.efi")
    for attempt in (1, 2):
        with Vm(f"Secure Boot: неподписанная копия A, включение {attempt}", disk, secure=True) as vm:
            try:
                vm.expect("Новый пароль:", 90)
            except AssertionError:
                assert "agos.slot=a" not in vm.text, "неподписанный UKI запустился"
                continue
            assert "agos.slot=b" in vm.cmdline(), vm.cmdline()
            print(f"uki: копия B поднялась с включения {attempt}")
            break
    else:
        raise AssertionError("с неподписанной копией A копия B так и не поднялась")
    # Целиком неподписанный диск не должен запуститься вовсе.
    disk = fresh("unsigned.img")
    with Vm("Secure Boot: неподписанный образ не грузится", disk, secure=True) as vm:
        try:
            vm.expect("Новый пароль:", 60)
        except AssertionError:
            pass
        else:
            raise AssertionError("неподписанный образ загрузился под Secure Boot")


def main() -> None:
    scenarios = (two_failures, broken_uki, efi_key_does_not_count, update_from_flash, trial_from_flash, secure_boot)
    failed = []
    for scenario in scenarios:
        try:
            scenario()
        except (AssertionError, subprocess.SubprocessError, OSError) as e:
            failed.append(scenario.__name__)
            print(f"uki: НЕ ПРОШЛО {scenario.__name__}: {e}", flush=True)
            log = m2_boot.CONSOLE
            if log.is_file():
                print("\n".join(log.read_text(encoding="utf-8", errors="replace").splitlines()[-50:]), flush=True)
    if failed:
        sys.exit(f"uki: не прошли: {', '.join(failed)}")
    print("uki: всё сошлось")


if __name__ == "__main__":
    main()
