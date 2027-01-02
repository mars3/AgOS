# Выполняется внутри контейнера Alpine, см. tests/program_alpine.sh
bad=0
check() { what=$1; shift; if "$@" > /tmp/said 2>&1; then echo "хорошо: $what"; else echo "ПЛОХО: $what"; tail -n 15 /tmp/said; bad=1; fi; }
no() { ! "$@"; }
has() { grep -q -e "$2" "$1"; }

# У AgOS здесь память, а не файлы контейнера.
mount -t tmpfs tmpfs /run
apk add -q bash btrfs-progs squashfs-tools util-linux util-linux-misc || exit 1

echo "== пробная копия системы"
B=/work/base
mkdir -p $B
apk add -q --root $B --initdb --keys-dir /etc/apk/keys --repositories-file /repo/build/repositories \
	alpine-base bash btrfs-progs python3 foot nano htop less doas doas-sudo-shim xwayland labwc font-liberation mesa-dri-gallium mesa-gles mesa-egl grim wtype wlrctl xwininfo shared-mime-info dbus bubblewrap curl ca-certificates || exit 1
cp /repo/build/repositories $B/etc/apk/repositories
cp /etc/apk/keys/* $B/etc/apk/keys/
echo linux-lts >> $B/etc/apk/world
# Каталог программ проверяется целиком, а ядро в пробной копии лишнее: его строка нужна только programs.sh.
ROOTFS=$B NO_WINDOW=1 bash /repo/build/programs.sh || exit 1
check "ядро закреплено на своей версии" grep -qE '^linux-lts=[0-9]' $B/etc/apk/world
sed -i '/^linux-lts/d' $B/etc/apk/world
install -D -m 0644 /repo/cloud/code/foot.ini $B/usr/share/agos/foot.ini
install -D -m 0644 -t $B/usr/share/fonts/exo2 /repo/shell/fonts/*.ttf
chroot $B /usr/sbin/adduser -D -u 1000 agos
sed -i 's/^root:[^:]*:/root:!:/' $B/etc/shadow
mkdir -p $B/var/agos $B/boot
echo сборка-1 > $B/usr/share/agos/build-id
mksquashfs $B /work/system.img -comp zstd -quiet -no-progress || exit 1
sum=$(sha256sum /work/system.img)

truncate -s 6G /work/data.img; mkfs.btrfs -q /work/data.img; mkdir -p /mnt /sysroot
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
# Не chroot: из него ядро не даёт человеку своё пространство имён, а без него среда Ubuntu не открывается.
root() {
	unshare -m --propagation private sh -c 'cd /sysroot && mkdir -p run/oldroot && pivot_root . run/oldroot && cd / &&
		umount -l /run/oldroot && export PATH=/usr/sbin:/usr/bin:/sbin:/bin && exec /bin/sh -c "$1"' sh "$1"
}
user() { printf %s "$1" > /run/user-command; root 'exec /bin/su -s /bin/sh agos -c "$(cat /run/user-command)"'; }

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

echo "== список до первой загрузки Ubuntu"
root 'cut -f 1 /usr/share/agos/programs.tsv | grep -v "^#"' | sort > /tmp/want
user 'agos-program popular' > /tmp/popular
check "свой список виден сразу, без сети и без Ubuntu" [ "$(wc -l < /tmp/popular)" = "$(wc -l < /tmp/want)" ]
check "Ubuntu ещё не скачана" no test -e /sysroot/var/agos/ubuntu/ready
check "пока ничего не поставлено" [ -z "$(user 'agos-program list')" ]
check "без root не ставится" no user 'agos-program add galculator'

echo "== Ubuntu и поиск"
check "человек может приготовить Ubuntu и обновить список" user 'doas -n /usr/sbin/agos-program refresh'
tail -n 5 /sysroot/var/log/agos-program.log
check "Ubuntu приготовлена" test -e /sysroot/var/agos/ubuntu/ready
missing=
for name in $(cat /tmp/want); do
	root "agos-ubuntu run apt-cache show --no-all-versions $name" > /dev/null 2>&1 || missing="$missing $name"
done
check "весь свой список есть в Ubuntu" [ -z "$missing" ]
echo "нет:$missing"
user 'agos-program find калькулятор' | tee /tmp/found
check "по-русски находится калькулятор" sh -c 'head -n 1 /tmp/found | grep "^galculator	[^	]*	[0-9][0-9]*	-	.*	Калькулятор$"'
user 'agos-program find video editor' > /tmp/found; head -n 5 /tmp/found
check "по-английски находится kdenlive" grep -q ^kdenlive /tmp/found
check "чепуха не находится и не падает" [ -z "$(user 'agos-program find "\$(id);--root *zzqq"')" ]
user 'agos-program size galculator' | tee /tmp/size
check "размер известен" grep -qE '^[1-9][0-9]+	[1-9][0-9]+$' /tmp/size

echo "== установка"
( while :; do cat /run/agos/program 2>/dev/null; sleep 0.05; done ) > /tmp/progress & seen=$!
root 'agos-program add galculator x11-apps'; code=$?
kill $seen
check "поставилось" [ $code = 0 ]
check "ход виден" sh -c '[ "$(grep "^add	galculator x11-apps	[0-9]" /tmp/progress | sort -u | wc -l)" -gt 3 ]'
check "по окончании написано «готово»" grep -q '^done	galculator x11-apps	100' /run/agos/program
user 'agos-program list' | tee /tmp/list
check "в списке ровно две программы" sh -c '[ "$(cut -f 1,4 /tmp/list | sort | tr "\n\t" "  ")" = "galculator installed x11-apps installed " ]'
check "значок программы для экрана на месте" grep -q '^Exec=/usr/sbin/agos-ubuntu run galculator' /sysroot/var/agos/ubuntu/apps/galculator.desktop
check "в Alpine она не попала" no ls /sysroot/usr/bin/galculator
check "перевод на месте" sh -c 'ls /sysroot/var/agos/ubuntu/root/usr/share/locale*/ru/LC_MESSAGES/galculator.mo'
root 'agos-program add net-takoj-programmy' | tee /tmp/none
check "про несуществующую сказано словами" grep -q 'Такой программы нет: net-takoj-programmy' /tmp/none
root 'agos-program add firefox' | tee /tmp/none
check "пакет-обёртка Snap не ставится" grep -q 'только пакет Snap' /tmp/none
check "ключ вместо имени не проходит" no root 'agos-program add --allow-unauthenticated'
check "выпуск вместо имени не проходит" no root 'agos-program add gimp/resolute'
check "чужое не удаляется" no root 'agos-program del libc6'
root 'fallocate -l $(($(df -Pk /var | awk "NR == 2 { print \$4 }") - 700000))K /var/заполнено'
sync
root 'agos-program add libreoffice' | tee /tmp/none; rm -f /sysroot/var/заполнено
check "без места не ставит и говорит сколько нужно" grep -q 'Не хватает места: нужно [0-9]* МБ' /tmp/none
check "внутри Ubuntu человек не root" [ "$(user 'agos-ubuntu run id -u')" = 1000 ]
check "свои файлы из Ubuntu видны" user 'echo своё > ~/проба && agos-ubuntu run grep своё /home/agos/проба'
check "система AgOS из Ubuntu не видна" no user 'agos-ubuntu run test -e /usr/sbin/agos-program'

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
agos-ubuntu run galculator &
sleep 6; wlrctl toplevel list; grim /tmp/2-galculator.png
agos-ubuntu run xeyes &
for i in 1 2 3 4 5 6 7 8 9 10; do sleep 1; xwininfo -name xeyes > /tmp/x11 2>&1 && grep -q 'Map State: IsViewable' /tmp/x11 && echo 'xeyes на экране' && break; done; cat /tmp/x11; sleep 1; grim /tmp/3-x11.png
labwc --exit
S
chmod +x /sysroot/tmp/drive
cp -r /repo/build/files/labwc /sysroot/tmp/labwc
# Нажимать клавиши и снимать экран разрешаем только здесь.
sed -i '/<privilegedInterfaces>/,/<\/privilegedInterfaces>/d' /sysroot/tmp/labwc/rc.xml
user 'export XDG_RUNTIME_DIR=/run/user/1000 HOME=/home/agos WLR_BACKENDS=headless WLR_RENDERER=pixman WLR_LIBINPUT_NO_DEVICES=1; timeout 90 dbus-run-session labwc -C /tmp/labwc -s /tmp/drive > /tmp/labwc.log 2>&1'
cat /sysroot/tmp/drive.log; tail -n 5 /sysroot/tmp/labwc.log
cp /sysroot/tmp/*.png /out/shots/
check "окно терминала названо agos-terminal" grep -q '^agos-terminal: ' /sysroot/tmp/drive.log
check "программа GTK открылась" grep -q '^galculator: ' /sysroot/tmp/drive.log
check "программа X11 открылась" grep -q '^xeyes на экране' /sysroot/tmp/drive.log
root 'echo своё > /etc/своё; echo сеть > /etc/проба'
halt_

echo "== второе включение"
boot ""
check "пакет Ubuntu пережил перезагрузку" user 'agos-ubuntu run test -x /usr/bin/galculator'
check "и настройки тоже" has /sysroot/etc/своё своё
root 'agos-program del galculator'
check "удалилась" no root 'test -e /var/agos/ubuntu/root/usr/bin/galculator'
check "и значок убран" no root 'test -e /var/agos/ubuntu/apps/galculator.desktop'
check "осталась вторая" [ "$(user 'agos-program list' | cut -f 1)" = x11-apps ]
check "обычный apk работает" root 'apk add -q nmap && nmap --version'
halt_

echo "== новая сборка"
echo сборка-2 > /tmp/build-id
mkdir -p /tmp/new && unsquashfs -q -f -d /tmp/new/root /work/system.img > /dev/null && cp /tmp/build-id /tmp/new/root/usr/share/agos/build-id
cp /work/system.img /work/system-1.img && rm /work/system.img && mksquashfs /tmp/new/root /work/system.img -comp zstd -quiet -no-progress
boot ""
check "пакеты Ubuntu остаются и на новой сборке" user 'agos-ubuntu run test -x /usr/bin/xeyes'
halt_
mv /work/system-1.img /work/system.img

echo "== безопасный режим"
boot 1
check "программ Alpine от человека нет" no root 'test -e /usr/bin/nmap'
check "система закрыта от записи" no root 'touch /usr/x'
check "вернуть заводскую можно отсюда" root 'agos-program reset'
halt_

echo "== заводская система"
boot ""
check "программ больше нет" no root 'test -e /usr/bin/nmap'
check "и Ubuntu тоже" no root 'test -e /var/agos/ubuntu'
check "свои настройки системы убраны" no ls /sysroot/etc/своё
check "пароль остался" root 'grep "^agos:\$6" /etc/shadow'
check "просьба вернуть выполнена один раз" no ls /sysroot/var/agos/reset-system
halt_
check "копия системы не изменилась" [ "$(sha256sum /work/system.img)" = "$sum" ]
exit $bad
