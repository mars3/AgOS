"""Стол агента по-настоящему: agos-pilot от root, настоящий labwc, AT-SPI и программы. Мы вместо agos-tools.

Запуск внутри tests/pilot_inside.sh. Приложения берутся из AGOS_APPS (или /usr/share/applications).
"""

import json
import os
import pathlib
import socket
import subprocess
import sys
import threading
import time

SHARE = pathlib.Path("/run/agos/pilot")
TOOLS = "/run/agos/pilot.sock"
AGOS, PILOT = (__import__("pwd").getpwnam(n) for n in ("agos", "agos-pilot"))
ok = True


def check(what, good, more=""):
    global ok
    ok &= bool(good)
    print(("есть  " if good else "НЕТ   ") + what + ("" if good else f": {more}"), flush=True)


def wait(what, done, seconds=20):
    until = time.time() + seconds
    while time.time() < until:
        if done():
            return check(what, True)
        time.sleep(0.2)
    check(what, False, "не дождались")


for d, mode in (("/run/agos", 0o755), ("/run/agos/pilot", 0o2750), ("/run/agos-pilot", 0o700), ("/var/agos/pilot", 0o700)):
    pathlib.Path(d).mkdir(parents=True, exist_ok=True)
    os.chmod(d, mode)
os.chown(SHARE, PILOT.pw_uid, AGOS.pw_gid)
os.chmod(SHARE, 0o2750)
for d in ("/run/agos-pilot", "/var/agos/pilot"):
    os.chown(d, PILOT.pw_uid, PILOT.pw_gid)
pathlib.Path(TOOLS).unlink(missing_ok=True)
door = socket.socket(socket.AF_UNIX)
door.bind(TOOLS)
os.chown(TOOLS, 0, PILOT.pw_gid)
os.chmod(TOOLS, 0o660)
door.listen()
door.settimeout(20)


def serve():
    """Как supervise-daemon: вышел, поднять снова."""
    while True:
        subprocess.run([os.environ.get("AGOS_PILOT", "/usr/libexec/agos-pilot")])
        time.sleep(1)


threading.Thread(target=serve, daemon=True).start()
link = None


def ask(*parts):
    global link
    if link is None:
        link = door.accept()[0].makefile("rw", encoding="utf-8")
    link.write("\t".join(parts) + "\n")
    link.flush()
    word, _, text = link.readline().rstrip("\n").partition("\t")
    print(f"      {' | '.join(parts)} -> {word} {text}", flush=True)
    return word == "ok", text


def human(word, user=AGOS):
    """Как экран человека: сокет «Стоп» и снимка."""
    code = (
        "import socket,sys;s=socket.socket(socket.AF_UNIX);s.settimeout(5);s.connect('/run/agos/pilot/control.sock');"
        "s.sendall(sys.argv[1].encode());s.shutdown(socket.SHUT_WR);print(s.recv(16).decode().strip())"
    )
    done = subprocess.run([sys.executable, "-c", code, word], user=user.pw_uid, group=AGOS.pw_gid, extra_groups=[], capture_output=True, text=True)
    return done.stdout.strip() if done.returncode == 0 else "отказ"


def running():
    """Программы пользователя стола, кроме самой службы."""
    found = {}
    for p in pathlib.Path("/proc").iterdir():
        try:
            if p.name.isdigit() and p.stat().st_uid == PILOT.pw_uid:
                name = (p / "comm").read_text().strip()
                if name != "agos-pilot" and "State:\tZ" not in (p / "status").read_text():
                    found[int(p.name)] = name
        except OSError:
            pass
    return found


ask_ok, said = ask("look")
check("без открытой программы смотреть нечего", not ask_ok, said)
check("пока не просили, стол не запущен", not running() and not (SHARE / "state.json").exists(), running())
ask_ok, said = ask("open", "agos-terminal")
check("терминал агенту не открывается", not ask_ok and not running(), said)

ask_ok, said = ask("open", os.environ.get("FORM_APP", "agos-browser"), *os.environ.get("FORM_URL", "http://127.0.0.1:8000/").split())
check("стол запускается по просьбе", ask_ok, said)
pids = running()
check("композитор свой и от своего пользователя", "labwc" in pids.values(), pids)
wait("человеку видно, что стол открыт", lambda: (SHARE / "state.json").exists())


def look():
    good, text = ask("look")
    return text if good else ""


wait("кнопки читаются по названиям", lambda: "Показать" in look() and "Отправить" in look(), 40)

# Поле и нажатие: что получила страница, видно по названию кнопки после нажатия.
good, found = ask("field", "Имя")
check("поле находится по названию", good, found)
good, said = ask("write", found.split("\t")[0], "Марс")
check("текст вводится", good, said)
good, found = ask("find", "Показать")
good, said = ask("press", found.split("\t")[0])
check("кнопка нажимается", good, said)
wait("программа получила и нажатие, и текст", lambda: "Привет, Марс" in look())

good, said = ask("field", "Пароль")
check("поле пароля не заполняется никогда", not good and "Пароли" in said, said)
check("в списке нет значения пароля", "секрет123" not in look())

# Свои клавиатура и мышь: у стола нет устройств компьютера, а его процессы не видят дом человека.
pid = next(p for p, n in running().items() if n == "labwc")
groups = next(line for line in pathlib.Path(f"/proc/{pid}/status").read_text().splitlines() if line.startswith("Groups:")).split()[1:]
check("у стола нет групп, значит нет ни ввода, ни видеокарты", not groups, groups)
seen = subprocess.run(["nsenter", "-t", str(pid), "-m", "ls", "/home", "/run/user"], capture_output=True, text=True).stdout
check("дома и сеанса человека столу не видно", "agos" not in seen and "1000" not in seen, seen)
check("у человека они на месте", pathlib.Path("/home/agos/тайна.txt").exists())

check("чужой пользователь стол не остановит", human("stop", __import__("pwd").getpwnam("nobody")) == "отказ" and "labwc" in running().values())
check("человек получает снимок", human("shot") == "ok")
shot = SHARE / "view.png"
check("снимок читает человек и не читают остальные", shot.exists() and shot.stat().st_gid == AGOS.pw_gid and shot.stat().st_mode & 0o007 == 0, shot.exists() and oct(shot.stat().st_mode))
if shot.exists() and os.environ.get("SHOTS"):
    pathlib.Path(os.environ["SHOTS"], "desk.png").write_bytes(shot.read_bytes())

human("stop")
wait("«Стоп» закрывает все программы стола", lambda: not running())
wait("и убирает состояние со снимком", lambda: not (SHARE / "state.json").exists() and not shot.exists())

# После остановки служба поднимается чистой и работает снова.
link = None
good, said = ask("open", "agos-editor")
check("после «Стоп» стол открывается снова", good, said)


def type_in_editor():
    good, found = ask("field", "")
    return good and ask("write", found.split("\t")[0], "заметка агента")[0]


wait("в редакторе на своём столе текст вводится", type_in_editor, 30)
good, said = ask("stop")
check("агент сам закрывает стол", good, said)
wait("программ стола не осталось", lambda: not running())

print("стол агента: всё проверено" if ok else "стол агента: есть провалы")
sys.stdout.flush()
os._exit(0 if ok else 1)
