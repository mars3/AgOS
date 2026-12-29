#!/usr/bin/env python3
"""Программа «Агенты» без окна, для проверки. `manage JSON` или `ask АГЕНТ ВОПРОС [act]`. В образ не входит."""

import json
import socket
import sys


def talk(path: str, text: str) -> str:
    s = socket.socket(socket.AF_UNIX)
    s.settimeout(90)
    s.connect(path)
    s.sendall(text.encode())
    s.shutdown(socket.SHUT_WR)
    return s.makefile(encoding="utf-8").read()


if sys.argv[1] == "manage":
    print(talk("/run/agos/cloud.sock", sys.argv[2] + "\n").strip())
else:
    ask = {"agent": sys.argv[2], "question": sys.argv[3], "act": "act" in sys.argv[4:]}
    said = talk("/run/agos/outside.sock", "ask\n" + json.dumps(ask))
    assert said.startswith("ready\n") and said.endswith("\0"), repr(said)
    print(said[6:-1].replace("\1", "СБОЙ: ").replace("\2", "").replace("\3", ""))
