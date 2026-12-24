#!/usr/bin/env python3
"""Образ M2 задаёт пароль при первом запуске, не пишет на чужой диск и доходит до login:."""

from __future__ import annotations

import hashlib
import os
import signal
import socket
import subprocess
import sys
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
IMAGE = ROOT / "build" / "out" / "agos.img"
FOREIGN = ROOT / "build" / "out" / "foreign.img"
PARTS = ROOT / ".build" / "parts.env"
PORT = 44777
NEED = (
    "AGOS_M2_OK",
    "root_ro=yes",
    "etc_overlay=yes",
    "home_subvol=yes",
    "var_subvol=yes",
    "models_subvol=yes",
    "models_quota=12884901888",
    "slot_b=system",
    "data_mapper=yes",
    "login:",
)


def fail(message: str, text: str = "") -> None:
    print(f"m2-boot: {message}", file=sys.stderr)
    if text:
        print("--- конец консоли ---", file=sys.stderr)
        print(text[-6000:], file=sys.stderr)
    sys.exit(1)


def sha256_file(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as handle:
        for chunk in iter(lambda: handle.read(1024 * 1024), b""):
            digest.update(chunk)
    return digest.hexdigest()


def assert_image_has_no_secret(password: str) -> None:
    if not PARTS.is_file():
        fail(f"нет {PARTS}, сначала: make image")
    start = None
    for line in PARTS.read_text(encoding="utf-8").splitlines():
        if line.startswith("DATA_START="):
            start = int(line.split("=", 1)[1])
    if start is None:
        fail("в parts.env нет DATA_START")
    with IMAGE.open("rb") as handle:
        handle.seek(start * 512)
        head = handle.read(512)
    if head.startswith(b"LUKS"):
        fail("в образе уже есть заголовок LUKS")
    if head != b"\x00" * len(head):
        fail("раздел данных в образе не пустой")
    slot = ROOT / ".build" / "stage" / "slot.img"
    if slot.is_file() and password.encode("utf-8") in slot.read_bytes():
        fail("пароль лежит в squashfs")


def main() -> None:
    if not IMAGE.is_file():
        fail(f"нет {IMAGE}")
    password = (ROOT / "build" / "factory.pass").read_text(encoding="utf-8").strip()
    if len(password) < 8:
        fail("в build/factory.pass меньше 8 знаков")
    assert_image_has_no_secret(password)
    FOREIGN.write_bytes(b"AGOS-FOREIGN-DISK\n" + b"\x5a" * (32 * 1024 * 1024))
    foreign_before = sha256_file(FOREIGN)
    env = os.environ.copy()
    env["AGOS_BOOT_CHECK"] = "m2"
    env["AGOS_SERIAL_PORT"] = str(PORT)
    env["AGOS_IMAGE"] = str(IMAGE)
    env["AGOS_FOREIGN_IMAGE"] = str(FOREIGN)
    proc = subprocess.Popen(
        ["build/run.sh"],
        cwd=ROOT,
        env=env,
        start_new_session=True,
    )
    sock = None
    text = ""
    sent_new = False
    sent_confirm = False
    sent_old = False
    deadline = time.time() + 420
    try:
        while sock is None and time.time() < deadline:
            if proc.poll() is not None:
                fail(f"QEMU завершился с кодом {proc.returncode} до консоли", text)
            try:
                sock = socket.create_connection(("127.0.0.1", PORT), timeout=2)
            except OSError:
                time.sleep(0.2)
        if sock is None:
            fail("последовательный порт QEMU не открылся", text)
        sock.settimeout(1)
        while time.time() < deadline:
            if proc.poll() is not None and not text:
                fail(f"QEMU завершился с кодом {proc.returncode} до консоли", text)
            try:
                chunk = sock.recv(4096)
            except TimeoutError:
                chunk = b""
            except OSError:
                chunk = b""
            if chunk:
                text += chunk.decode("utf-8", errors="replace")
            if (not sent_new) and "AGOS_ASK_NEW_PASSPHRASE" in text:
                sock.sendall(password.encode("utf-8") + b"\n")
                sent_new = True
            if sent_new and (not sent_confirm) and "AGOS_ASK_CONFIRM" in text:
                sock.sendall(password.encode("utf-8") + b"\n")
                sent_confirm = True
            if (
                (not sent_new)
                and (not sent_old)
                and "AGOS_ASK_PASSPHRASE" in text
            ):
                sock.sendall(password.encode("utf-8") + b"\n")
                sent_old = True
            if "AGOS_FOREIGN_RO=0" in text:
                fail("чужой диск не переведён в только чтение", text)
            if (sent_confirm or sent_old) and all(token in text for token in NEED):
                if "AGOS_FOREIGN_RO=" not in text:
                    fail("нет отметки о чужих дисках", text)
                after = sha256_file(FOREIGN)
                if after != foreign_before:
                    fail("чужой диск изменился")
                print("m2-boot: хорошо, пароль задан при запуске, чужой диск не изменился, консоль ответила login:")
                return
            if proc.poll() is not None:
                fail(f"QEMU завершился с кодом {proc.returncode} до полной проверки", text)
        fail("за 420 секунд загрузка не подтвердила разметку M2", text)
    finally:
        if sock is not None:
            sock.close()
        if proc.poll() is None:
            os.killpg(proc.pid, signal.SIGTERM)
            try:
                proc.wait(timeout=10)
            except subprocess.TimeoutExpired:
                os.killpg(proc.pid, signal.SIGKILL)
                proc.wait(timeout=10)


if __name__ == "__main__":
    main()
