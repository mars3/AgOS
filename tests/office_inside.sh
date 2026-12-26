# Выполняется внутри контейнера Alpine, см. tests/office_alpine.sh
# Библиотеки те же, что в образе: недостающая найдётся здесь.
apk add --no-cache -q $(grep -vE '^(linux-lts|sof-firmware|llama|whisper|systemd-boot|firefox)' /repo/build/world) \
	grim wtype wlrctl python3 procps-ng nodejs util-linux-misc py3-lxml zip
mkdir -p /usr/share/fonts/inter
cp /repo/shell/fonts/*.ttf /usr/share/fonts/inter/; fc-cache
/repo/apps/install.sh /
/repo/apps/genoffice/install "$(ls -d /repo/.packages/genoffice-*)" /out/electron /
for file in agos-office resources/native/xlsx-sidecar; do
	ldd /usr/lib/agos-genoffice/$file > /tmp/ldd 2>&1 || { grep -i 'error\|not found' /tmp/ldd; exit 1; }
done
du -sm /usr/lib/agos-genoffice
# Для проверки помощника: страницы офиса отвечают на порту, который виден только из его же песочницы.
sed -i 's|--ozone-platform=wayland|& --remote-debugging-port=9333|' /usr/bin/agos-office
printf '#!/bin/sh\necho "$0 $*" >> /tmp/asked\n' > /usr/bin/agos-agents
chmod +x /usr/bin/agos-agents
for name in agos-browser agos-files; do cp /usr/bin/agos-agents /usr/bin/$name; done
glib-compile-schemas /usr/share/glib-2.0/schemas
adduser -D -u 1000 agos
install -d -m 700 -o agos /run/user/1000
mkdir -p /run/agos; touch /tmp/asked; chmod 666 /tmp/asked
python3 /repo/tests/office_mock.py /run/agos/openai.sock /out/requests.jsonl &
touch /run/agos/broker.sock

cat > /tmp/session <<'S'
export XDG_RUNTIME_DIR=/run/user/1000 HOME=/home/agos WLR_BACKENDS=headless WLR_RENDERER=pixman WLR_LIBINPUT_NO_DEVICES=1 XKB_DEFAULT_LAYOUT=us
cd; mkdir -p Документы .ssh .config
echo ключ > .ssh/id; echo тайна > .netrc
python3 /repo/tests/office_docs.py Документы
cp /repo/tests/data/plan.pptx Документы/План.pptx
cp -r /repo/build/files/labwc /tmp/labwc-conf
sed -i '/<privilegedInterfaces>/,/<\/privilegedInterfaces>/d' /tmp/labwc-conf/rc.xml
labwc -C /tmp/labwc-conf -s /tmp/drive > /tmp/labwc.log 2>&1
S
cat > /tmp/drive <<'S'
#!/bin/sh
exec > /out/drive.log 2>&1
shot() { sleep "${2:-2}"; grim "/out/shots/$1.png"; }
check() { what=$1; shift; if "$@"; then echo "хорошо: $what"; else echo "ПЛОХО: $what"; fi; }
no() { ! "$@"; }
wtype -s 400000 -k Shift_L &
docs=$HOME/Документы
agos-office > /tmp/office.log 2>&1 &
sleep 15
shot 1-home
check "окно офиса" sh -c 'wlrctl toplevel list | grep "^agos-office: "'
p=$(pgrep -f 'agos-genoffice/agos-office --ozone' | tail -1)
root=/proc/$p/root
echo "видит дома: $(ls -A "$root$HOME" | tr '\n' ' ')"
check "ключи и пароли закрыты" sh -c "[ -z \"\$(ls -A $root$HOME/.ssh)\" ] && [ ! -s $root$HOME/.netrc ]"
check "чужие настройки закрыты" [ "$(ls -A "$root$HOME/.local/share" | tr '\n' ' ')" = "Trash agos-office " ]
check "документы доступны" [ -f "$root$docs/Отчёт.docx" ]
check "из служб AgOS виден только вход к ИИ" [ "$(ls -A "$root/run/agos")" = openai.sock ]
check "сетевых карт нет" [ "$(grep -c : "/proc/$p/net/dev")" = 1 ]
r=$(pgrep -f 'agos-office --type=renderer' | head -1)
check "песочница самого Chromium включена" sh -c "grep -q 'Seccomp:.*2' /proc/$r/status"
agos-office "$docs/Отчёт.docx" >> /tmp/office2.log 2>&1
sleep 8
agos-office "$docs/Расходы.xlsx" >> /tmp/office2.log 2>&1
sleep 8
agos-office "$docs/План.pptx" >> /tmp/office2.log 2>&1
shot 2-slides 8
check "окно одно" [ "$(wlrctl toplevel list | grep -c '^agos-office: ')" = 1 ]
touch /tmp/ready
n=0; while [ ! -e /tmp/cdp ] && [ $n -lt 150 ]; do n=$((n + 1)); sleep 1; done
shot 3-end
check "«Подключить другой ИИ» открывает «Агенты»" grep -q '^/usr/bin/agos-agents' /tmp/asked
printf 'folder /home/agos/.ssh\nfolder /etc\nurl file:///etc/passwd\nrm -rf /\nurl https://example.org/a b\n' > "$XDG_RUNTIME_DIR/agos-office/ask"
sleep 2
cat /tmp/asked
check "лишние просьбы не выполняются" [ "$(grep -vc agos-agents /tmp/asked)" = 1 ]
ps -eo rss,args | grep '[a]gos-genoffice' | awk '{s+=$1} END {print "память, МБ:", s/1024}'
pkill -f 'agos-genoffice/agos-office --ozone'; sleep 4
agos-office "$docs/Расходы.xlsx" > /tmp/office3.log 2>&1 &
shot 4-again 15
check "после внезапного закрытия открывается снова" sh -c 'wlrctl toplevel list | grep -q "^agos-office: "'
pkill -f 'agos-genoffice/agos-office --ozone'; sleep 2
grep -v 'dbus\|dconf\|drm' /tmp/office.log | head -30; cat /tmp/office2.log | grep -v 'dbus\|dconf\|drm' | head -10
echo "проверка дошла до конца"
labwc --exit
S
chmod +x /tmp/drive; chmod 777 /out /out/shots
su agos -s /bin/sh -c 'timeout 420 sh /tmp/session' &
session=$!
n=0; while [ ! -e /tmp/ready ] && [ $n -lt 150 ]; do n=$((n + 1)); sleep 1; done
p=$(pgrep -f 'agos-genoffice/agos-office --ozone' | tail -1)
nsenter -t "$p" -n node --no-warnings /repo/tests/office_app.mjs || echo "ПЛОХО: помощник" > /out/app.log
touch /tmp/cdp
wait $session || true
python3 /repo/tests/office_docs.py --check /home/agos/Документы || echo "ПЛОХО: файл" >> /out/app.log
cat /out/drive.log; tail -5 /tmp/labwc.log
grep -q "проверка дошла до конца" /out/drive.log
! grep -q "ПЛОХО" /out/drive.log
[ ! -e /out/app.log ] || { cat /out/app.log; exit 1; }
