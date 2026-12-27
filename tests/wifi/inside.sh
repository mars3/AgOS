#!/bin/sh
# Первый процесс виртуальной машины из tests/wifi_vm.sh.
export PATH=/usr/sbin:/usr/bin:/sbin:/bin AGOS_WIFI_CLASS=0x0200 AGOS_WIFI_FAST=30
mount -t proc proc /proc
mount -t sysfs sysfs /sys
mount -t devtmpfs devtmpfs /dev
mkdir -p /run /var/log /var/agos /tmp
dmesg -n 1
log=/var/log/agos-wifi.log
told=/run/agos/wifi

die() {
	echo "НЕ ПРОШЛО: $*"
	cat $told $log
	dmesg | tail -n 30
	poweroff -f
}
until_told() { # слово секунды
	n=0
	until grep -q "^$1" $told 2>/dev/null; do n=$((n + 1)); [ $n -lt "$2" ] || die "не дождались $1: $what"; sleep 1; done
}
# Сеть поднимает NetworkManager. Здесь его место занимает этот цикл с тем же именем.
manager() {
	printf '#!/bin/sh\nwhile :; do sleep 100; done\n' > /tmp/NetworkManager
	chmod +x /tmp/NetworkManager
	/tmp/NetworkManager &
	while :; do
		[ -e /tmp/hold ] || for net in /sys/class/net/eth*; do ip link set "${net##*/}" up 2>/dev/null; done
		sleep 0.5
	done
}
start() { /usr/libexec/agos-wifi & service=$!; }

modprobe e1000e || die "нет драйвера"
manager &
sleep 2
card=$(basename "$(readlink -f /sys/class/net/eth0/device)")
dev=/sys/bus/pci/devices/$card
port=$(basename "$(readlink -f "$dev/..")")
echo "ядро $(uname -r), карта $card, порт $port"
[ -w "/sys/bus/pci/devices/$port/reset_subordinate" ] || die "нет reset_subordinate"
start

what="обычная работа"
until_told ok 20
[ "$(cat "$dev/power/control")" = on ] || die "адаптеру разрешено засыпать"
for file in "$dev"/link/l1_aspm; do [ ! -e "$file" ] || [ "$(cat "$file")" = 0 ] || die "ASPM включён"; done
grep -q "$card" /var/agos/wifi || die "адаптер не запомнен"
[ ! -s $log ] || die "журнал не пуст без сбоев"
echo "прошло: $what"

what="адаптер пропал с шины"
echo 1 > "$dev/remove"
[ ! -e "$dev" ] || die "карта не убралась"
until_told lost 20
until_told ok 40
[ -e "$dev/driver" ] || die "карта не вернулась"
grep -q "отпал: адаптер пропал с шины" $log && grep -q "Вернулся через" $log || die "нет записи в журнале"
echo "прошло: $what"

what="драйвер отвалился"
echo "$card" > "$dev/driver/unbind"
until_told lost 20
until_told ok 40
echo "прошло: $what"

what="адаптер не включается"
# Пока файл есть, сеть никто не поднимает: так выглядит зависший адаптер. Сброс порта и новая карта.
before=$(stat -c %i "$dev/")
touch /tmp/hold
ip link set eth0 down
until_told lost 30
rm /tmp/hold
until_told ok 40
[ "$(stat -c %i "$dev/")" != "$before" ] || die "карта не создана заново"
echo "прошло: $what"

what="выключен клавишей"
modprobe mac80211_hwsim radios=1 || die "нет mac80211_hwsim"
rfkill block all
touch /tmp/hold
ip link set eth0 down
tried=$(grep -c Попытка $log)
until_told off 20
sleep 8
[ "$(grep -c Попытка $log)" = "$tried" ] || die "включал выключенное человеком"
rm /tmp/hold
rfkill unblock all
until_told ok 30
echo "прошло: $what"

what="адаптера нет уже при включении"
kill $service
echo 1 > "$dev/remove"
rm $told
start
until_told lost 30
until_told ok 40
echo "прошло: $what"

what="адаптер не возвращается"
kill $service
rm $told
mv /lib/modules /lib/modules.away
echo "$card" > "$dev/driver/unbind"
rmmod e1000e
AGOS_WIFI_FAST=100
start
until_told dead 120
grep -q "Не вернулся за 8 попыток" $log || die "нет итога в журнале"
echo "прошло: $what"

mv /lib/modules.away /lib/modules
what="адаптера нет, и его ещё не видели"
# Запомнен адаптер другого компьютера: брать его адрес нельзя, но поискать надо.
kill $service
echo 1 > "$dev/remove"
sed -i 's/^[^ ]*/0000000000000000/' /var/agos/wifi
rm $told
tried=$(grep -c Попытка $log)
start
modprobe e1000e
until_told ok 40
[ "$(grep -c Попытка $log)" = "$tried" ] || die "искал адаптер другого компьютера"
grep -q "нашёлся после сброса портов" $log && ! grep -q '^0000000000000000' /var/agos/wifi || die "адаптер не запомнен"
echo "прошло: $what"

what="остановка перед перезагрузкой"
kill $service
/usr/libexec/agos-wifi park
[ ! -e "$dev/driver" ] || die "адаптер остался включён"
[ "$(cat /sys/kernel/reboot/mode) $(cat /sys/kernel/reboot/type)" = "cold pci" ] || die "перезагрузка не холодная"
echo "прошло: $what"

grep -v '^  ' $log
echo "ВСЁ ПРОШЛО"
reboot -f
