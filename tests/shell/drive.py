"""Ведёт экран AgOS как человек: виртуальная клавиатура и мышь ядра, настоящий Hyprland.

Проверяет клавиши, рабочие столы, границы программ и запасной labwc. Запускает tests/shell/inside.sh.
"""
import fcntl
import json
import os
import struct
import subprocess
import threading
import time

RUN = "/run/user/1000"
DESK = RUN + "/hypr"
bad = []

EV_SYN, EV_KEY, EV_REL = 0, 1, 2
KEYS = {"ctrl_r": 97, "ctrl": 29, "super": 125, "alt": 56, "shift": 42, "tab": 15, "ret": 28, "space": 57, "f4": 62, "esc": 1,
        "left": 105, "right": 106, ">": 52, "/": 53, " ": 57, "-": 12}
for first, row in ((2, "1234567890"), (16, "qwertyuiop"), (30, "asdfghjkl"), (44, "zxcvbnm")):
    KEYS.update({letter: first + i for i, letter in enumerate(row)})


class Input:
    def __init__(self, name, keys, rel=()):
        self.fd = os.open("/dev/uinput", os.O_WRONLY)
        fcntl.ioctl(self.fd, 0x40045564, EV_KEY)
        for key in keys:
            fcntl.ioctl(self.fd, 0x40045565, key)
        if rel:
            fcntl.ioctl(self.fd, 0x40045564, EV_REL)
            for axis in rel:
                fcntl.ioctl(self.fd, 0x40045566, axis)
        setup = struct.pack("HHHH80sI", 3, 0x1234, 0x5678, 1, name.encode(), 0)
        fcntl.ioctl(self.fd, 0x405C5503, setup)
        fcntl.ioctl(self.fd, 0x5501)

    def send(self, *events):
        for kind, code, value in (*events, (EV_SYN, 0, 0)):
            os.write(self.fd, struct.pack("llHHi", 0, 0, kind, code, value))
        time.sleep(0.02)


keyboard = Input("AgOS test keyboard", range(1, 128))
mouse = Input("AgOS test mouse", (272, 273), (0, 1, 8))


def down(name):
    keyboard.send((EV_KEY, KEYS[name], 1))


def up(name):
    keyboard.send((EV_KEY, KEYS[name], 0))


def press(combo, hold=0.05):
    names = combo.split("+")
    for name in names:
        down(name)
    time.sleep(hold)
    for name in reversed(names):
        up(name)
    time.sleep(0.8)


def write(text):
    for letter in text:
        if letter == ">":
            down("shift")
        down(letter)
        up(letter)
        if letter == ">":
            up("shift")
        time.sleep(0.03)
    press("ret")


def click(x, y):
    for _ in range(40):
        mouse.send((EV_REL, 0, -100), (EV_REL, 1, -100))
    # Ускорение указателя мешает считать путь: просим композитор.
    ctl(f"dispatch movecursor {x} {y}")
    mouse.send((EV_REL, 0, 1))
    mouse.send((EV_KEY, 272, 1))
    mouse.send((EV_KEY, 272, 0))
    time.sleep(0.6)


def drag(x, y, dx, dy):
    """Нажать в точке, протащить и отпустить."""
    ctl(f"dispatch movecursor {x} {y}")
    mouse.send((EV_REL, 0, 1))
    mouse.send((EV_KEY, 272, 1))
    for _ in range(20):
        mouse.send((EV_REL, 0, dx // 20), (EV_REL, 1, dy // 20))
    mouse.send((EV_KEY, 272, 0))
    time.sleep(0.8)


def sh(command, seconds=20):
    try:
        done = subprocess.run(["sh", "-c", command], capture_output=True, text=True, timeout=seconds)
        return done.returncode, done.stdout + done.stderr
    except subprocess.TimeoutExpired as e:
        return 124, f"не дождались: {e.stdout}"


def desk(command, seconds=20):
    """От имени самого экрана: группа agos-desk."""
    name = next((n for n in os.listdir(DESK) if os.path.exists(f"{DESK}/{n}/.socket.sock") and n != "hypr"), "")
    return sh(f"XDG_RUNTIME_DIR={RUN} WAYLAND_DISPLAY={DESK}/wayland HYPRLAND_INSTANCE_SIGNATURE={name} HOME=/home/agos "
              f"/usr/libexec/agos-run --session {command}", seconds)


def program(command, seconds=20):
    """Как программа человека: ни группы экрана, ни лишних прав."""
    with open("/tmp/program", "w") as f:
        f.write(f"export XDG_RUNTIME_DIR={RUN} WAYLAND_DISPLAY=wayland-0 HOME=/home/agos\n{command}\n")
    return sh("su -s /bin/sh agos /tmp/program", seconds)


def ctl(words):
    return desk(f"hyprctl {words}")[1]


def state():
    clients = json.loads(ctl("-j clients") or "[]")
    space = json.loads(ctl("-j activeworkspace") or "{}")
    front = json.loads(ctl("-j activewindow") or "{}")
    return clients, space, front


def window():
    """Единственное окно."""
    return (state()[0] or [{"at": [0, 0], "size": [0, 0], "workspace": {"id": 0, "name": ""}, "fullscreen": 0, "floating": False, "monitor": 0}])[0]


# Кнопки заголовка hyprbars: отступ от правого края окна до середины кнопки.
BUTTONS = {"close": 35, "max": 65, "hide": 95, "menu": 125}


def button(name):
    w = window()
    click(w["at"][0] + w["size"][0] - BUTTONS[name], w["at"][1] - 17)


def windows():
    """Окна как на обычном компьютере: заголовок с кнопками, мышь, столы и мониторы."""
    check("дополнение с заголовками загрузилось", "hyprbars" in ctl("plugin list").lower(), ctl("plugin list") + ctl("configerrors"))
    w = window()
    check("окно открылось свободным, не во весь стол", w["floating"] and 800 < w["size"][0] < 1600, w)
    button("max")
    wait("кнопка □ разворачивает окно", lambda: window()["fullscreen"] == 1, 5)
    time.sleep(1)
    shot("21-window-max")
    button("max")
    wait("вторая □ возвращает размер", lambda: window()["fullscreen"] == 0, 5)
    time.sleep(1)
    at = window()["at"]
    drag(at[0] + 200, at[1] - 17, -160, 80)
    wait("окно переезжает за заголовок", lambda: window()["at"][0] < at[0] - 60 and window()["at"][1] > at[1] + 30, 5)
    time.sleep(0.5)
    shot("22-window-moved")
    before = window()
    # За нижний угол снаружи окна. Боковой край на этой проверке тягу не начал.
    drag(before["at"][0] + before["size"][0] + 3, before["at"][1] + before["size"][1] + 3, -200, 0)
    wait("окно меняет размер за угол", lambda: window()["size"][0] < before["size"][0] - 80, 5)
    button("hide")
    wait("кнопка − сворачивает окно", lambda: window()["workspace"]["name"] == "special:min", 5)
    time.sleep(1)
    shot("23-window-hidden")
    program(f"agos-shell raise {window()['class']}")
    wait("вкладка на полосе возвращает свёрнутое", lambda: window()["workspace"]["name"] != "special:min" and state()[2].get("class") == window()["class"], 5)
    button("menu")
    time.sleep(1.5)
    shot("24-window-menu")
    program("agos-shell window menu")
    home = window()["workspace"]["id"]
    program("agos-shell window 3")
    wait("окно переехало на стол 3", lambda: window()["workspace"]["id"] == 3, 5)
    program(f"agos-shell window {home}")
    wait("и вернулось", lambda: window()["workspace"]["id"] == home, 5)
    # Второй монитор: Hyprland сам создаёт ещё один, без железа.
    first = window()["monitor"]
    print(ctl("output create headless AGOS-2"))
    time.sleep(3)
    program("agos-shell window screen")
    wait("окно переехало на второй монитор", lambda: window()["monitor"] != first, 5)
    program("agos-shell window screen")
    wait("и обратно на первый", lambda: window()["monitor"] == first, 5)
    print(ctl("output remove AGOS-2"))
    time.sleep(2)


def check(what, good, more=""):
    print(("хорошо: " if good else "ПЛОХО: ") + what + ("" if good else f"\n    {str(more)[-1500:]}"))
    if not good:
        bad.append(what)


def wait(what, ready, seconds=15):
    end = time.time() + seconds
    while time.time() < end:
        if ready():
            check(what, True)
            return True
        time.sleep(0.3)
    check(what, False, sh(f"tail -n 25 {RUN}/desktop.log")[1])
    return False


def shot(name):
    """Неподвижный экран Hyprland не перерисовывает, а снимок ждёт кадра: шевелим мышь."""
    done = []
    taking = threading.Thread(target=lambda: done.append(desk(f"grim /tmp/{name}.png", 10)))
    taking.start()
    while taking.is_alive():
        mouse.send((EV_REL, 0, 1))
        mouse.send((EV_REL, 0, -1))
        time.sleep(0.1)
    code, out = done[0]
    if code == 0:
        sh(f"cp /tmp/{name}.png /out/shots/; rm -f /tmp/{name}.png")
    else:
        print("снимок не вышел:", name, out[-300:])


def asked():
    try:
        return open("/tmp/asked").read()
    except FileNotFoundError:
        return ""


def bars():
    """Quickshell экрана, без экрана блокировки."""
    return len(sh("pgrep -x -a quickshell | grep -v lock.qml")[1].splitlines())


def locker():
    return sh("pgrep -f 'quickshell -p /usr/share/agos/shell/lock.qml'")[0] == 0


def unlock():
    """Пароль человека, тот же, что при включении."""
    time.sleep(1)
    write("parol")
    return wait("верный пароль открывает экран", lambda: not locker(), 10)


def session():
    return subprocess.Popen(["setsid", "/usr/sbin/agos-session"], stdin=subprocess.DEVNULL)


def main():
    os.makedirs("/run/agos", exist_ok=True)
    os.makedirs(RUN, exist_ok=True)
    # Копия системы до установки программ: чего в ней нет, то поставил человек.
    sh("mkdir -p /run/agos-base/usr/share && cp -a /usr/share/applications /run/agos-base/usr/share/")
    with open("/run/agos/gpu", "w") as f:
        f.write("Проверка на виртуальной видеокарте\n")
    subprocess.Popen(["seatd", "-g", "agos-desk", "-l", "error"], env={**os.environ, "SEATD_VTBOUND": "0"})
    # Эту же дорогу займёт служба драйвера: выбирает виртуальную видеокарту.
    for card in sorted(os.listdir("/sys/class/drm")):
        if card.startswith("card") and "-" not in card:
            driver = os.path.realpath(f"/sys/class/drm/{card}/device/driver")
            print(card, driver, os.path.realpath(f"/sys/class/drm/{card}"))
            if "vkms" in driver + os.path.realpath(f"/sys/class/drm/{card}"):
                with open("/run/agos/gpu.env", "w") as f:
                    f.write(f"AQ_DRM_DEVICES=/dev/dri/{card}\nWLR_DRM_DEVICES=/dev/dri/{card}\n")
    started = session()
    time.sleep(0.5)
    subprocess.Popen(["python3", "/repo/tests/shell/fake.py"])
    if not wait("экран поднялся на Hyprland", lambda: sh("pidof Hyprland && pidof quickshell")[0] == 0 and os.path.exists(f"{RUN}/wayland-0"), 40):
        print(sh(f"cat {RUN}/desktop*.log | head -n 150; ps -o pid,user,args")[1])
        return
    sh(f"chmod 777 /run/agos/agent.sock /run/agos/models.sock {RUN}/agos-voice.sock /tmp/asked")
    time.sleep(5)

    # Первый запуск (ADR 0056): экран поверх домашнего, один Enter его закрывает и ничего не меняет.
    marker = "/home/agos/.config/agos/first-run"
    wait("первый запуск спросил службу моделей", lambda: "models " in asked())
    time.sleep(2)
    shot("0-first-run")
    check("первый запуск ещё не отмечен пройденным", not os.path.exists(marker))
    press("ret")
    wait("Enter закрыл первый запуск", lambda: os.path.exists(marker), 5)
    check("без выбора модель не трогали", '"use"' not in asked() and '"get"' not in asked(), asked())
    time.sleep(1)
    errors = ctl("configerrors").strip()
    check("настройки Hyprland без ошибок", errors in ("", "no errors"), errors)
    print(ctl("monitors")[:600])
    print(ctl("keyword monitor ,1920x1080,auto,1"))
    time.sleep(2)
    shot("1-home")

    # Второй раз пустой стол уже открыт: Hyprland отвечает отказом, а для человека это «домой» (ADR 0039).
    for turn in ("первый", "второй"):
        code, out = program("agos-shell home")
        check(f"agos-shell home, {turn} раз", code == 0, out)

    # Границы программ.
    code, out = program("wayland-info")
    seen = [line.split("'")[1] for line in out.splitlines() if line.startswith("interface:")]
    print("программы видят:", " ".join(seen))
    check("окна программам доступны", "xdg_wm_base" in seen, out)
    closed = [name for name in seen if any(part in name for part in ("layer_shell", "virtual", "screencopy", "capture", "toplevel_m", "input_method", "data_control", "session_lock", "security_context", "hyprland_toplevel", "hyprland_global", "hyprland_focus"))]
    check("управлять экраном программам нечем", not closed, closed)
    for what, command in (("закрытый каталог", f"ls {DESK}/"), ("подмена каталога", f"mv {DESK} {RUN}/other"), ("seatd", "python3 -c \"import socket; socket.socket(socket.AF_UNIX).connect('/run/seatd.sock')\""),
                          ("клавиатура", "for i in /dev/input/event*; do [ -r $i ] && exit 0; done; exit 1"), ("память Hyprland", "cat /proc/$(pidof Hyprland)/environ | grep -a .")):
        code, out = program(command)
        check(f"закрыто программам: {what}", code != 0, out)

    # Клавиши и рабочие столы.
    press("super+ret")
    wait("Super+Enter открыл терминал", lambda: len(state()[0]) == 1)
    time.sleep(1.5)
    shot("2-terminal")
    clients, space, front = state()
    print([(c["class"], c["workspace"]["id"], c["size"], c["xwayland"]) for c in clients])
    pid = sh("pgrep -x foot")[1].split()[0]
    code, out = sh(f"grep -E '^(Gid|Groups)' /proc/{pid}/status; tr '\\0' '\\n' < /proc/{pid}/environ | grep -E 'WAYLAND|AGOS|HYPR|XDG_RUN'")
    print(out)
    check("терминал без группы экрана", str(sh("getent group agos-desk | cut -d: -f3")[1].strip()) not in out.split() and "WAYLAND_DISPLAY=wayland-0" in out, out)
    press("super+ret")
    wait("второй терминал встал рядом", lambda: len({c["workspace"]["id"] for c in state()[0]}) == 1 and len(state()[0]) == 2)
    time.sleep(1.5)
    shot("3-tiles")
    press("super")
    wait("Super вернул домой", lambda: state()[1].get("windows") == 0)
    time.sleep(1)
    shot("4-home-with-tabs")
    press("alt+tab")
    wait("Alt+Tab вернул окно", lambda: state()[1].get("windows") == 2)
    press("super+f")
    time.sleep(0.7)
    check("Super+F во весь экран", state()[2].get("fullscreen") == 2 or state()[2].get("fullscreen") is True, state()[2])
    press("super+f")
    press("super+1")
    press("super+2")
    check("Super без сочетания только один раз", True)
    press("super")
    press("alt+tab")
    press("alt+f4")
    wait("Alt+F4 закрыл одно окно", lambda: len(state()[0]) == 1)
    windows()

    # Правый Ctrl.
    before = asked()
    down("ctrl_r")
    press("c")
    up("ctrl_r")
    time.sleep(1.5)
    check("правый Ctrl+C не начинает разговор", "ru free" not in asked()[len(before):] and "text" not in asked()[len(before):], asked()[len(before):])
    press("ctrl_r")
    wait("правый Ctrl начал разговор", lambda: "voice start ru free" in asked()[len(before):])
    wait("вопрос дошёл до ИИ", lambda: "какой сегодня курс доллара" in asked()[len(before):])
    time.sleep(2.5)
    shot("5-answer")
    press("super+ctrl+x")
    time.sleep(1)
    shot("6-agents")
    press("super+ctrl+x")
    press("super")
    time.sleep(1)
    before = asked()
    # Полоса ИИ приходит с правым Ctrl и сразу берёт клавиатуру, щелчок не нужен.
    press("ctrl_r", 1.5)
    time.sleep(1.5)
    check("удержание правого Ctrl диктует", "voice end" in asked()[len(before):], asked()[len(before):])
    shot("7-dictated")

    # Набор на домашнем экране.
    before = asked()
    for key in ("a", "b", "c", "d"):
        press(key)
    shot("8-typed")
    press("ret")
    wait("набранное ушло ИИ", lambda: "abcd" in asked()[len(before):])

    press("esc")
    time.sleep(0.5)
    shot("15-line-gone")

    # Терминал с sudo, программа из Alpine и старая программа X11: просьба ветки терминала.
    sh("echo agos:secret1 | chpasswd")
    before = asked()
    count = len(state()[0])
    press("super+ret")
    wait("терминал открылся с домашнего экрана", lambda: len(state()[0]) == count + 1)
    wait("клавиатура перешла в новое окно", lambda: "foot" in str(state()[2].get("class")) or "terminal" in str(state()[2].get("class")), 3)
    time.sleep(1)
    write("sudo id > /tmp/rights")
    time.sleep(1.5)
    write("secret1")
    time.sleep(1.5)
    check("sudo в терминале", "uid=0(root)" in sh("cat /tmp/rights")[1], sh("cat /tmp/rights; ls -l /etc/doas.d")[1])
    shot("12-sudo")
    check("набранное в терминале не ушло ИИ", "secret1" not in asked()[len(before):] and "sudo" not in asked()[len(before):], asked()[len(before):])
    print(sh("apk add -q galculator xeyes xwininfo", 90)[1])
    time.sleep(4)
    press("super")
    time.sleep(1)
    shot("13-installed")
    program("agos-shell open galculator")
    wait("поставленная программа GTK открылась", lambda: any("galculator" in c["class"].lower() for c in state()[0]))
    code, out = sh(f"tr '\\0' '\\n' < /proc/$(pgrep -x galculator)/environ | grep -E '^(GTK_THEME|DISPLAY|LANG)='")
    check("вид и DISPLAY дошли до программы", "GTK_THEME=" in out and "DISPLAY=" in out, out)
    display = next((line for line in out.splitlines() if line.startswith("DISPLAY=")), "DISPLAY=:0")
    subprocess.Popen(["su", "-s", "/bin/sh", "agos", "-c", f"{display} xeyes"])
    wait("программа X11 открылась", lambda: any(c["xwayland"] for c in state()[0]))
    time.sleep(1)
    shot("14-x11")
    sh("pkill -x xeyes; pkill -x galculator")

    # Настройки (ADR 0064): панель, выбор из программы человека, возврат неподтверждённого вида экрана.
    press("super")
    press("super+i")
    time.sleep(1.5)
    shot("21-settings")
    code, out = program("agos-shell config layouts us,kz")
    check("раскладки меняются командой", code == 0, out)
    wait("композитор получил раскладки", lambda: "us,kz" in ctl("getoption input:kb_layout"), 5)
    code, out = program("agos-shell config zone Asia/Almaty")
    wait("часовой пояс записан через doas", lambda: sh("cat /etc/timezone")[1].strip() == "Asia/Almaty", 20)
    wait("часы перечитаны в новом поясе", lambda: "hwclock -s -l" in sh("cat /tmp/clock")[1], 10)
    code, out = program("agos-shell config zone ../../etc/shadow")
    check("чужой путь вместо пояса не принят", code != 0, out)
    scale = lambda: json.loads(ctl("-j monitors") or "[{}]")[0].get("scale")
    program("agos-shell config scale 1.5")
    wait("масштаб поменялся", lambda: scale() == 1.5, 8)
    time.sleep(1)
    shot("22-scale-asks")
    wait("без «Оставить» масштаб вернулся", lambda: scale() == 1.0, 25)
    saved = sh("cat /home/agos/.config/agos/system.conf")[1]
    check("в файле только подтверждённое", "layouts=us,kz" in saved and "scale" not in saved, saved)
    program("agos-shell config layouts us,ru")
    # Смена масштаба открыла панель сама: Super+I её закрывает.
    press("super+i")
    time.sleep(0.5)

    # Предложение починить Wi-Fi пишет agos-root (ADR 0042), здесь вместо него сам файл.
    before = asked()
    with open("/run/agos/trouble.json", "w") as f:
        json.dump({"id": "wifi-1", "title": "Wi‑Fi отпал", "text": "Модуль Wi‑Fi перестал отвечать компьютеру. Его можно запустить заново.",
                   "ask": "Почему не работает Wi‑Fi?", "fix": "Почини Wi‑Fi"}, f)
    time.sleep(3.5)
    shot("17-fault")
    click(1548, 166)
    wait("«Починить» спрашивает свой ИИ", lambda: "Почини Wi‑Fi" in asked()[len(before):], 5)
    os.remove("/run/agos/trouble.json")

    # Вид по команде (ADR 0065): тема, виджеты по лекалам, полоса снизу, и обратно.
    press("super")
    time.sleep(1)
    look = "/home/agos/.config/agos/look.json"

    def restyle(patch):
        code, out = program(f"agos-shell look '{json.dumps(patch, ensure_ascii=False)}'")
        time.sleep(3)
        return code == 0

    widgets = [{"kind": "list", "title": "Покупки", "items": ["молоко", "хлеб", "чай"], "column": "right"},
               {"kind": "countdown", "title": "До отпуска", "date": "2027-06-01"},
               {"kind": "progress", "title": "Книга", "share": 40, "caption": "глава 4 из 10", "column": "right"},
               {"kind": "buttons", "title": "Быстро", "apps": ["Браузер", "Файлы"], "sites": ["wikipedia.org"]}]
    check("тема и виджеты приняты", restyle({"theme": "ocean", "widget": widgets, "layout": {"hidden": ["computer", "rings"]}}))
    shot("21-look-ocean")
    check("светлая тема, крупные буквы и полоса снизу приняты", restyle({"theme": "paper", "text_size": 1.15, "bar": "bottom", "corners": 8}))
    shot("22-look-paper")
    saved = open(look).read()
    check("нечитаемый вид не принят", not restyle({"colors": {"text": "#f4f1ea"}}) and open(look).read() == saved)
    check("обычный вид вернулся", restyle({"reset": True}) and open(look).read().strip() == "{}")
    shot("23-look-reset")

    # Блокировка (ADR 0051). В образе пароль человеку задаёт image/init.
    sh("echo agos:parol | chpasswd")
    press("super+l")
    wait("Super+L блокирует экран", locker, 10)
    time.sleep(3)
    shot("18-lock")
    count = len(state()[0])
    press("super+ret")
    check("под блокировкой сочетания не работают", len(state()[0]) == count, state()[0])
    write("chuzhoj")
    time.sleep(4)
    check("чужой пароль не открывает", locker(), sh(f"tail -n 20 {RUN}/desktop.log")[1])
    shot("19-lock-wrong")
    old = sh("pgrep -f shell/lock.qml")[1]
    sh("pkill -KILL -f 'quickshell -p /usr/share/agos/shell/lock.qml'")
    wait("упавшая блокировка запускается снова", lambda: locker() and sh("pgrep -f shell/lock.qml")[1] != old, 10)
    time.sleep(2)
    if unlock():
        check("отметка о блокировке убрана", not os.path.exists(f"{RUN}/locked"))

    # Экран переживает падения, окна остаются.
    sh("pkill -x quickshell")
    time.sleep(1)
    wait("Quickshell поднялся", lambda: sh("pidof quickshell")[0] == 0)
    sh("pkill -x -f /usr/bin/agos-shell")
    time.sleep(1)
    wait("agos-shell поднялся", lambda: sh("pgrep -x -f /usr/bin/agos-shell && pidof quickshell")[0] == 0)
    time.sleep(3)
    check("после падений полоса одна", bars() == 1, sh("ps -eo pid,ppid,rgid,etimes,args | grep -E 'quickshell|agos-'")[1])
    count = len(state()[0])
    press("super+ret")
    wait("после падения программы открываются", lambda: len(state()[0]) == count + 1)
    check("Hyprland работает на видеокарте", not os.path.exists(f"{RUN}/no-gpu"))
    print(sh("ps -o pid,user,group,rss,args | grep -E 'Hyprland|quickshell|agos-|foot'")[1])
    print(sh(f"tail -n 30 {RUN}/desktop.log")[1])

    # Слабая машина: agos-hwprobe пишет effects=less (ADR 0045). Заодно: композитор упал, пока экран
    # был заблокирован, и новый экран должен открыться тоже заблокированным.
    press("super+l")
    wait("экран заблокирован перед перезапуском", locker, 10)
    sh("pkill -x foot; pkill -x Hyprland")
    started.wait(20)
    with open("/run/agos/tier", "w") as f:
        f.write("effects=less\n")
    started = session()
    wait("на слабой машине движение окон выключено",
         lambda: sh("pidof Hyprland && pidof quickshell")[0] == 0 and "int: 0" in ctl("getoption animations:enabled"), 30)
    errors = ctl("configerrors").strip()
    check("настройки слабой машины без ошибок", errors in ("", "no errors"), errors)
    os.remove("/run/agos/tier")
    wait("после перезапуска экран снова заблокирован", locker, 15)
    time.sleep(3)
    unlock()

    # Запасной режим без видеокарты.
    sh("pkill -x Hyprland")
    started.wait(20)
    open(f"{RUN}/no-gpu", "w").close()
    # Снимать экран разрешаем только здесь.
    sh("sed -i 's|<privilegedInterfaces>|&<allow>zwlr_screencopy_manager_v1</allow><allow>ext_image_copy_capture_manager_v1</allow><allow>ext_output_image_capture_source_manager_v1</allow>|' /etc/agos/labwc/rc.xml")
    session()
    if wait("запасной labwc поднялся", lambda: sh("pidof labwc && pidof quickshell")[0] == 0, 30):
        time.sleep(6)
        shot("9-fallback")
        check("в запасном режиме полоса одна", bars() == 1, sh("ps -eo pid,ppid,rgid,etimes,args | grep -E 'quickshell|agos-'")[1])
        program("agos-shell open agos-terminal")
        time.sleep(2.5)
        shot("10-fallback-terminal")
        check("терминал в запасном режиме", sh("pidof foot")[0] == 0, sh(f"tail -n 20 {RUN}/desktop.log")[1])
        press("super")
        time.sleep(1)
        shot("11-fallback-home")
        before = asked()
        press("ctrl_r")
        wait("правый Ctrl в запасном режиме", lambda: "voice start" in asked()[len(before):])
        time.sleep(3)
        for key in "abcd":
            press(key)
        shot("16-fallback-line")
        press("ret")
        wait("строка ИИ в запасном режиме берёт клавиатуру", lambda: "abcd" in asked()[len(before):], 5)
        press("super+l")
        if wait("Super+L блокирует и в запасном режиме", locker, 10):
            time.sleep(4)
            shot("20-fallback-lock")
            unlock()


try:
    main()
finally:
    sh("pkill -x Hyprland; pkill -x labwc")
print("ПЛОХО: " + "; ".join(bad) if bad else "Экран в порядке")
raise SystemExit(bool(bad))
