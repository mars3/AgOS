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
    # Любая ссылка и любое поле здесь есть. Кнопку «Найти» служба должна показать человеку.
    answer = {
        "active": opened,
        "find": f"{opened}#1\t{'press' if rest[:1] == ['найти'] else 'go'}\t{rest[0] if rest else ''}",
        "field": f"{opened}#2\t{rest[0] if rest else ''}",
        # Вид всегда один и тот же, с одним виджетом: проверке нужна только заплатка, её печатает строка выше.
        "look_now": '{"widgets":[{"id":"w1","kind":"list","title":"Покупки","items":["молоко"]}]}',
    }.get(word, "")
    s.sendall(f"ok\t{answer}\n".encode())
