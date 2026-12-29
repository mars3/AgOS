#!/bin/sh
# Починка Wi‑Fi и браузера без настоящего железа (ADR 0042).
set -eu
cd "$(dirname "$0")/.."
T=$(mktemp -d)
trap 'rm -rf "$T"' EXIT
mkdir -p "$T/bin" "$T/sys/bus/pci/devices" "$T/sys/class/net" "$T/init"
: > "$T/log"
for name in rfkill nmcli modprobe rc-service su pkill; do
	printf '#!/bin/sh\necho "%s $*" >> "%s/log"\n[ ! -f "%s/%s.do" ] || . "%s/%s.do"\n' $name "$T" "$T" $name "$T" $name > "$T/bin/$name"
done
printf '#!/bin/sh\nexit 1\n' > "$T/bin/pgrep"
printf '#!/bin/sh\necho 1000\n' > "$T/bin/id"
printf '#!/bin/sh\n' > "$T/bin/sleep"
printf '#!/bin/sh\n' > "$T/init/agos-wifi"
chmod +x "$T/bin"/* "$T/init/agos-wifi"
fix() { PATH="$T/bin:$PATH" AGOS_SYS=$T/sys AGOS_RUN=$T/run AGOS_WAIT=3 AGOS_INIT=$T/init sh build/files/agos-fix "$@"; }
same() { [ "$1" = "$2" ] || { echo "ждали: $2"; echo "вышло: $1"; exit 1; }; }

# Модуля нет: просим шину поискать и честно говорим, что не вышло.
if said=$(fix wifi); then exit 1; fi
same "$said" "Модуль Wi‑Fi не ответил. Выключите компьютер полностью, отсоедините зарядку на полминуты и включите"
same "$(cat "$T/sys/bus/pci/rescan")" 1
grep -q 'rc-service -q agos-wifi restart' "$T/log"

# Модуль есть без драйвера: драйвер запускает его, сеть поднимается.
dev=$T/sys/bus/pci/devices/0000:02:00.0
mkdir -p "$dev"; echo 0x028000 > "$dev/class"; echo pci:x > "$dev/modalias"
echo "mkdir -p $T/sys/class/net/wlan0/wireless; echo down > $T/sys/class/net/wlan0/operstate" > "$T/modprobe.do"
if said=$(fix wifi); then exit 1; fi
same "$said" "Модуль Wi‑Fi работает, но к сети не подключился. Выберите сеть на полосе"
same "$(cat "$T/sys/bus/pci/drivers_probe")" 0000:02:00.0
echo "echo up > $T/sys/class/net/wlan0/operstate" > "$T/rc-service.do"
same "$(fix wifi)" "Wi‑Fi подключён"
# Уже работает: драйвер не трогаем.
: > "$T/log"
same "$(fix wifi)" "Wi‑Fi подключён"
if grep -q -e modprobe -e rc-service "$T/log"; then cat "$T/log"; exit 1; fi

fix browser | grep -q 'без видеокарты'
grep -q "su -s /bin/sh agos -c mkdir -p '$T/run/user/1000/agos-browser-watch'" "$T/log"
grep -q 'pkill -TERM -u agos' "$T/log"
if fix 'rm -rf' > /dev/null; then exit 1; fi
echo "Починка проверена"
