#!/usr/bin/env python3
"""Сеанс человека для проверки: вместо экрана выполняет просьбы службы инструментов и печатает их.

В образ не входит. Запускается от пользователя agos, другим служба соединение закрывает.
"""

import socket

s = socket.socket(socket.AF_UNIX)
s.connect("/run/agos/desk.sock")
opened = ""
for line in s.makefile(encoding="utf-8"):
    print(line.rstrip("\n"), flush=True)
    word, *rest = line.rstrip("\n").split("\t")
    if word == "open":
        opened = rest[0]
    s.sendall(f"ok\t{opened if word == 'active' else ''}\n".encode())
