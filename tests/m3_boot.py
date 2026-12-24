#!/usr/bin/env python3
"""M3: три записи загрузчика, счётчик в имени файла, после двух попыток — safe."""

from __future__ import annotations

import os
import re
import signal
import socket
import subprocess
import sys
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
IMAGE = ROOT / "build" / "out" / "agos.img"
PARTS = ROOT / ".build" / "parts.env"
ESP = ROOT / ".build" / "stage" / "esp-check.img"
PORT = 44779


def fail(message: str, text: str = "") -> None:
    print(f"m3-boot: {message}", file=sys.stderr)
    if text:
        print("--- конец консоли ---", file=sys.stderr)
        print(text[-4000:], file=sys.stderr)
    sys.exit(1)


def load_parts() -> dict[str, int]:
    if not PARTS.is_file():
        fail(f"нет {PARTS}, сначала: make image")
    out: dict[str, int] = {}
    for line in PARTS.read_text(encoding="utf-8").splitlines():
        if "=" not in line:
            continue
        key, value = line.split("=", 1)
        out[key] = int(value)
    for key in ("ESP_START", "ESP_SECTORS"):
        if key not in out:
            fail(f"в parts.env нет {key}")
    return out


def entry_names() -> tuple[list[str], list[str]]:
    parts = load_parts()
    if ESP.exists():
        ESP.unlink()
    subprocess.run(
        [
            "dd",
            f"if={IMAGE}",
            f"of={ESP}",
            "bs=512",
            f"skip={parts['ESP_START']}",
            f"count={parts['ESP_SECTORS']}",
            "conv=sparse",
            "status=none",
        ],
        check=True,
    )
    script = r"""
set -euo pipefail
cd /workspace/agos
AGOS_ROOT=$(pwd)
. build/common.sh
TOOL="$AGOS_ROOT/.build/alpine"
bind_work "$TOOL"
tool_sh "mdir -b -i /work/stage/esp-check.img ::/loader/entries"
tool_sh "mtype -i /work/stage/esp-check.img ::/loader/entries/agos-b.conf"
"""
    proc = subprocess.run(
        ["bash", "-c", script],
        cwd=ROOT,
        check=False,
        text=True,
        capture_output=True,
    )
    if proc.returncode != 0:
        fail(f"mdir ESP: {proc.stderr.strip() or proc.stdout.strip()}")
    names = []
    conf_b = []
    for line in proc.stdout.splitlines():
        line = line.strip()
        if not line or line.startswith("Volume") or line.startswith("Directory"):
            continue
        if line.endswith(".conf"):
            names.append(Path(line.replace("\\", "/")).name)
            continue
        if line.startswith("linux "):
            conf_b.append(line)
    return names, conf_b


def boot_until(slot: str) -> str:
    env = os.environ.copy()
    env["AGOS_BOOT_CHECK"] = "m3"
    env["AGOS_SERIAL_PORT"] = str(PORT)
    env["AGOS_IMAGE"] = str(IMAGE)
    proc = subprocess.Popen(
        ["build/run.sh"],
        cwd=ROOT,
        env=env,
        start_new_session=True,
    )
    sock = None
    text = ""
    deadline = time.time() + 120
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
        token = f"AGOS_SLOT={slot}"
        while time.time() < deadline:
            try:
                chunk = sock.recv(4096)
            except TimeoutError:
                chunk = b""
            except OSError:
                chunk = b""
            if chunk:
                text += chunk.decode("utf-8", errors="replace")
            if "AGOS_HASH_OK" in text and token in text:
                time.sleep(1)
                return text
            if proc.poll() is not None:
                fail(f"QEMU завершился с кодом {proc.returncode} до {token}", text)
        fail(f"за 120 секунд не было {token}", text)
    finally:
        if sock is not None:
            sock.close()
        if proc.poll() is None:
            os.killpg(proc.pid, signal.SIGTERM)
            try:
                proc.wait(timeout=15)
            except subprocess.TimeoutExpired:
                os.killpg(proc.pid, signal.SIGKILL)
                proc.wait(timeout=10)
    return text


def main() -> None:
    if not IMAGE.is_file():
        fail(f"нет {IMAGE}")
    before, conf_b = entry_names()
    print("m3-boot: записи до загрузки:", " ".join(before))
    for name in ("agos-a+2.conf", "agos-b.conf", "agos-safe.conf"):
        if name not in before:
            fail(f"на ESP нет {name}: {before}")
    if "linux /b/vmlinuz" not in conf_b:
        fail(f"у копии B нет своего ядра: {conf_b}")

    boot_until("a")
    after1, _ = entry_names()
    print("m3-boot: после первой попытки:", " ".join(after1))
    if "agos-a+1-1.conf" not in after1 or "agos-a+2.conf" in after1:
        fail(f"счётчик не стал +1-1: {after1}")

    boot_until("a")
    after2, _ = entry_names()
    print("m3-boot: после второй попытки:", " ".join(after2))
    if "agos-a+0-2.conf" not in after2:
        fail(f"счётчик не стал +0-2: {after2}")

    boot_until("safe")
    after3, _ = entry_names()
    print("m3-boot: после безопасного режима:", " ".join(after3))
    if "agos-a+0-2.conf" not in after3:
        fail(f"слот A снова выбран при нуле попыток: {after3}")
    if "agos-safe.conf" not in after3 or "agos-b.conf" not in after3:
        fail(f"пропала запись меню: {after3}")
    if any(re.fullmatch(r"agos-safe\+\d+(?:-\d+)?\.conf", name) for name in after3):
        fail(f"у безопасного режима появился счётчик: {after3}")
    print("m3-boot: хорошо, две неудачи слота A увели в безопасный режим")


if __name__ == "__main__":
    main()
