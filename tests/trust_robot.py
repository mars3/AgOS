#!/usr/bin/env python3
"""Человек для проверки: отвечает на вопросы службы прав вместо экрана доверия.

В образ не входит. Служба пускает только пользователя agos-trust, поэтому и робот
становится им. `try СОКЕТ` проверяет обратное: чужого не обслуживают.
"""

import json
import os
import pwd
import socket
import sys


def main() -> None:
    mode = sys.argv[1]
    s = socket.socket(socket.AF_UNIX)
    if mode == "try":
        s.settimeout(3)
        try:
            s.connect(sys.argv[2])
            sys.exit(0 if s.recv(1) else 1)
        except OSError:
            sys.exit(1)
    user = pwd.getpwnam("agos-trust")
    os.setgroups([])
    os.setgid(user.pw_gid)
    os.setuid(user.pw_uid)
    s.connect("/run/agos/trust.sock")
    for line in s.makefile(encoding="utf-8"):
        card = json.loads(line)
        if card and "id" in card:
            print(json.dumps(card, ensure_ascii=False))
            s.sendall(json.dumps({"id": card["id"], "yes": mode == "yes"}).encode() + b"\n")


main()
