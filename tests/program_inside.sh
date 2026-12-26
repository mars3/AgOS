# Выполняется внутри контейнера Alpine, см. tests/program_alpine.sh
bad=0
check() { what=$1; shift; if "$@" > /tmp/said 2>&1; then echo "хорошо: $what"; else echo "ПЛОХО: $what"; tail -n 15 /tmp/said; bad=1; fi; }
no() { ! "$@"; }
has() { grep -q -e "$2" "$1"; }

# У AgOS здесь память, а не файлы контейнера.
mount -t tmpfs tmpfs /run
apk add -q bash btrfs-progs squashfs-tools util-linux || exit 1

echo "== пробная копия системы"
B=/work/base
mkdir -p $B
apk add -q --root $B --initdb --keys-dir /etc/apk/keys --repositories-file /repo/build/repositories \
	alpine-base bash btrfs-progs python3 foot nano htop less doas doas-sudo-shim xwayland labwc font-liberation mesa-dri-gallium mesa-gles mesa-egl grim wtype wlrctl xwininfo shared-mime-info dbus || exit 1
cp /repo/build/repositories $B/etc/apk/repositories
cp /etc/apk/keys/* $B/etc/apk/keys/
echo linux-lts >> $B/etc/apk/world
# Каталог программ проверяется целиком, а ядро в пробной копии лишнее: его строка нужна только programs.sh.
ROOTFS=$B NO_WINDOW=1 bash /repo/build/programs.sh || exit 1
check "ядро закреплено на своей версии" grep -qE '^linux-lts=[0-9]' $B/etc/apk/world
sed -i '/^linux-lts/d' $B/etc/apk/world
install -D -m 0644 /repo/cloud/code/foot.ini $B/usr/share/agos/foot.ini
install -D -m 0644 -t $B/usr/share/fonts/inter /repo/shell/fonts/*.ttf
chroot $B /usr/sbin/adduser -D -u 1000 agos
sed -i 's/^root:[^:]*:/root:!:/' $B/etc/shadow
mkdir -p $B/var/agos $B/boot
echo сборка-1 > $B/usr/share/agos/build-id
mksquashfs $B /work/system.img -comp zstd -quiet -no-progress || exit 1
sum=$(sha256sum /work/system.img)

truncate -s 3G /work/data.img; mkfs.btrfs -q /work/data.img; mkdir -p /mnt /sysroot
mount /work/data.img /mnt && btrfs -q subvolume create /mnt/@var && btrfs -q subvolume create /mnt/@home && umount /mnt
mount -o subvol=@var /work/data.img /mnt && cp -a $B/var/. /mnt/ && umount /mnt
mkdir -p /tmp/h && mount -o subvol=@home /work/data.img /tmp/h && cp -a $B/home/. /tmp/h/ && umount /tmp/h

# Сами строки image/init, а не их пересказ.
sed -n '/^# «Вернуть заводскую систему»/,/^cat .*agos-system$/p' /repo/image/init | sed '$d' > /work/layer.sh
[ "$(wc -l < /work/layer.sh)" -gt 20 ] || { echo "в image/init не нашёлся слой программ"; exit 1; }
sed -n '/^# Тем же паролем/,/^fi/p' /repo/image/init > /work/password.sh
grep -q chpasswd /work/password.sh || exit 1

# Что делает image/init при включении. boot safe: безопасный режим.
boot() {
	safe=$1
	mount -o loop,ro /work/system.img /sysroot
	mount -o subvol=@var /work/data.img /mnt
	say() { echo "init: $*"; }
	. /work/layer.sh
	umount /mnt
	mount -o subvol=@var /work/data.img /sysroot/var
	mount -o subvol=@home /work/data.img /sysroot/home
	etc=/sysroot/var/agos
	[ -z "$safe" ] || etc=/run/safe-etc
	mkdir -p $etc/etc-upper $etc/etc-work
	mount -t overlay -o "lowerdir=$base/etc,upperdir=$etc/etc-upper,workdir=$etc/etc-work" overlay /sysroot/etc
	password=пробный-пароль-1
	. /work/password.sh
	cp /etc/resolv.conf /sysroot/etc/resolv.conf
	mount -t tmpfs tmpfs /sysroot/tmp
	mount -t proc proc /sysroot/proc
	mount --rbind /dev /sysroot/dev
	mount --rbind /run /sysroot/run
	mkdir -p /run/agos
}
halt_() {
	sync
	umount -R -l /sysroot
	[ ! -d /run/agos-base ] || umount -l /run/agos-base
	rm -rf /run/safe-etc /run/agos-base
	sleep 1
}
root() { chroot /sysroot /bin/sh -c "export PATH=/usr/sbin:/usr/bin:/sbin:/bin; $1"; }
user() { chroot /sysroot /bin/su -s /bin/sh agos -c "$1"; }

echo "== первое включение"
boot ""
check "корень записываемый" root 'touch /usr/x && rm /usr/x'
check "сама копия закрыта" no touch /run/agos-base/usr/x
check "слой сжимается" sh -c "mount -o subvol=@var /work/data.img /mnt; btrfs property get /mnt/agos/system/сборка-1/upper compression | grep zstd; e=\$?; umount /mnt; exit \$e"
check "обычный человек в систему не пишет" no user 'touch /usr/x'
cat > /sysroot/tmp/sudo.py <<'P'
import os, pty, sys, time
said, password, command = b"", sys.argv[1], sys.argv[2:]
pid, fd = pty.fork()
if pid == 0:
    os.execvp(command[0], command)
time.sleep(1)
os.write(fd, password.encode() + b"\n")
try:
    while chunk := os.read(fd, 4096):
        said += chunk
except OSError:
    pass
print(said.decode())
sys.exit(os.waitstatus_to_exitcode(os.waitpid(pid, 0)[1]))
P
check "sudo с паролем диска даёт root" user 'python3 /tmp/sudo.py пробный-пароль-1 sudo id | grep "uid=0"'
check "с чужим паролем не даёт" no user 'python3 /tmp/sudo.py другой sudo id | grep "uid=0"'
check "без пароля не даёт" no user 'doas -n id'

echo "== список и поиск"
check "человек может обновить список" user 'doas -n /usr/sbin/agos-program refresh'
root 'cut -f 1 /usr/share/agos/programs.tsv | grep -v "^#"' | sort > /tmp/want
root 'apk query --available --fields name $(grep -v "^#" /usr/share/agos/programs.tsv | cut -f 1)' | sed -n 's/^Name: //p' | sort -u > /tmp/there
check "весь свой список есть в Alpine" no grep -vxF -f /tmp/there /tmp/want
grep -vxF -f /tmp/there /tmp/want
user 'agos-program find калькулятор' | tee /tmp/found
check "по-русски находится калькулятор" sh -c 'head -n 1 /tmp/found | grep "^galculator	[^	]*	[0-9][0-9]*	-	.*	Калькулятор$"'
user 'agos-program find video editor' > /tmp/found; head -n 5 /tmp/found
check "по-английски находится kdenlive" grep -q ^kdenlive /tmp/found
user 'agos-program find htop' > /tmp/found
check "своё отмечено как часть системы" sh -c 'head -n 1 /tmp/found | grep "^htop	.*	system	"'
check "чепуха не находится и не падает" sh -c "[ -z \"\$(chroot /sysroot /bin/su -s /bin/sh agos -c 'agos-program find \"\\\$(id);--root *zzqq\"')\" ]"
check "пока ничего не поставлено" sh -c "[ -z \"\$(chroot /sysroot /bin/su -s /bin/sh agos -c 'agos-program list')\" ]"
user 'agos-program size galculator' | tee /tmp/size
check "размер известен" grep -qE '^[1-9][0-9]+	[1-9][0-9]+$' /tmp/size
check "свой список весь с версиями" sh -c "[ \"\$(chroot /sysroot /bin/su -s /bin/sh agos -c 'agos-program popular' | awk -F '\t' '\$2 != \"\"' | wc -l)\" = \"\$(wc -l < /tmp/want)\" ]"

echo "== установка"
check "без root не ставится" no user 'agos-program add galculator'
( while :; do cat /run/agos/program 2>/dev/null; sleep 0.05; done ) > /tmp/progress & seen=$!
root 'agos-program add galculator xeyes'; code=$?
kill $seen
check "поставилось" [ $code = 0 ]
check "ход виден" sh -c '[ "$(grep "^add	galculator xeyes	[0-9]" /tmp/progress | sort -u | wc -l)" -gt 3 ]'
check "по окончании написано «готово»" grep -q '^done	galculator xeyes	100' /run/agos/program
user 'agos-program list' | tee /tmp/list
check "в списке ровно две программы" sh -c '[ "$(cut -f 1,4 /tmp/list | sort | tr "\n\t" "  ")" = "galculator installed xeyes installed " ]'
check "значок программы на месте" ls /sysroot/usr/share/applications/galculator.desktop
check "которой нет в копии системы" no ls /run/agos-base/usr/share/applications/galculator.desktop
root 'agos-program add net-takoj-programmy' | tee /tmp/none
check "про несуществующую сказано словами" grep -q 'Такой программы нет: net-takoj-programmy' /tmp/none
check "и она не осталась в просьбах" no grep -q net-takoj /sysroot/etc/apk/world
check "ключ вместо имени не проходит" no root 'agos-program add --allow-untrusted'
check "чужая ветка не проходит" no root 'agos-program add gimp@edge'
check "часть системы не удаляется" no root 'agos-program del foot'
root 'fallocate -l 2300M /var/заполнено'; root 'agos-program add libreoffice' | tee /tmp/none; rm -f /sysroot/var/заполнено
check "без места не ставит и говорит сколько нужно" grep -q 'Не хватает места: нужно [0-9]* МБ' /tmp/none

echo "== терминал и старая программа X11 на экране"
install -d -m 700 -o 1000 /sysroot/run/user/1000
cat > /sysroot/tmp/drive <<'S'
#!/bin/sh
exec > /tmp/drive.log 2>&1
export LANG=ru_RU.UTF-8 GTK_THEME=Adwaita:dark
agos-terminal &
sleep 4
wtype ' id; ls /; sudo id'; wtype -k Return; sleep 2; wtype 'пробный-пароль-1'; wtype -k Return; sleep 2
wlrctl toplevel list
grim /tmp/1-terminal.png
galculator &
sleep 4; wlrctl toplevel list; grim /tmp/2-galculator.png
xeyes &
for i in 1 2 3 4 5 6 7 8 9 10; do sleep 1; xwininfo -name xeyes > /tmp/x11 2>&1 && grep -q 'Map State: IsViewable' /tmp/x11 && echo 'xeyes на экране' && break; done; cat /tmp/x11; sleep 1; grim /tmp/3-x11.png
labwc --exit
S
chmod +x /sysroot/tmp/drive
cp -r /repo/build/files/labwc /sysroot/tmp/labwc
# Нажимать клавиши и снимать экран разрешаем только здесь.
sed -i '/<privilegedInterfaces>/,/<\/privilegedInterfaces>/d' /sysroot/tmp/labwc/rc.xml
timeout 90 chroot /sysroot /bin/su -s /bin/sh agos -c 'export XDG_RUNTIME_DIR=/run/user/1000 HOME=/home/agos WLR_BACKENDS=headless WLR_RENDERER=pixman WLR_LIBINPUT_NO_DEVICES=1; dbus-run-session labwc -C /tmp/labwc -s /tmp/drive > /tmp/labwc.log 2>&1'
cat /sysroot/tmp/drive.log; tail -n 5 /sysroot/tmp/labwc.log
cp /sysroot/tmp/*.png /out/shots/
check "окно терминала названо agos-terminal" grep -q '^agos-terminal: ' /sysroot/tmp/drive.log
check "программа GTK открылась" grep -q '^galculator: ' /sysroot/tmp/drive.log
check "программа X11 открылась" grep -q '^xeyes на экране' /sysroot/tmp/drive.log
root 'echo своё > /etc/своё; echo сеть > /etc/проба'
halt_

echo "== второе включение"
boot ""
check "программы пережили перезагрузку" root 'apk info -e galculator && test -x /usr/bin/galculator'
check "и настройки тоже" has /sysroot/etc/своё своё
root 'agos-program del galculator'
check "удалилась" no root 'test -e /usr/bin/galculator'
check "осталась вторая" sh -c "[ \"\$(chroot /sysroot /usr/sbin/agos-program list | cut -f 1)\" = xeyes ]"
check "обычный apk работает" root 'apk add -q nmap && nmap --version'
halt_

echo "== безопасный режим"
boot 1
check "программ человека нет" no root 'test -e /usr/bin/nmap'
check "система закрыта от записи" no root 'touch /usr/x'
check "вернуть заводскую можно отсюда" root 'agos-program reset'
halt_

echo "== заводская система"
boot ""
check "программ больше нет" no root 'test -e /usr/bin/nmap'
check "свои настройки системы убраны" no ls /sysroot/etc/своё
check "пароль остался" root 'grep "^agos:\$6" /etc/shadow'
check "просьба вернуть выполнена один раз" no ls /sysroot/var/agos/reset-system
check "можно ставить снова" root 'agos-program add xeyes'
halt_
check "копия системы не изменилась" [ "$(sha256sum /work/system.img)" = "$sum" ]
exit $bad
