#!/usr/bin/env python3
"""Образ M1 доходит до приглашения консоли в QEMU."""

from __future__ import annotations

import os
import signal
import subprocess
import sys
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
LOG = ROOT / "build" / "out" / "serial.log"
IMAGE = ROOT / "build" / "out" / "agos-m1.img"


def fail(message: str) -> None:
    print(f"m1-boot: {message}", file=sys.stderr)
    if LOG.is_file():
        text = LOG.read_text(encoding="utf-8", errors="replace")
        print("--- конец serial.log ---", file=sys.stderr)
        print(text[-4000:], file=sys.stderr)
    sys.exit(1)


def main() -> None:
    if not IMAGE.is_file():
        fail(f"нет {IMAGE}")
    env = os.environ.copy()
    env["AGOS_BOOT_CHECK"] = "1"
    env["AGOS_IMAGE"] = str(IMAGE)
    proc = subprocess.Popen(
        ["build/run.sh"],
        cwd=ROOT,
        env=env,
        start_new_session=True,
    )
    deadline = time.time() + 180
    try:
        while time.time() < deadline:
            if LOG.is_file():
                text = LOG.read_text(encoding="utf-8", errors="replace")
                if "AgOS M1" in text and "login:" in text:
                    print("m1-boot: хорошо, консоль AgOS M1 ответила login:")
                    return
            if proc.poll() is not None:
                fail(f"QEMU завершился с кодом {proc.returncode} до приглашения")
            time.sleep(1)
        fail("за 180 секунд консоль не дошла до login:")
    finally:
        if proc.poll() is None:
            os.killpg(proc.pid, signal.SIGTERM)
            try:
                proc.wait(timeout=10)
            except subprocess.TimeoutExpired:
                os.killpg(proc.pid, signal.SIGKILL)
                proc.wait(timeout=10)


if __name__ == "__main__":
    main()
