#!/bin/sh
# Настоящие Claude Code и Codex в песочнице agos-code (ADR 0031). Без аккаунтов: вход делает только человек.
# Запускается от root внутри контейнера: tests/code_alpine.sh. Нужен интернет.
set -eu
as_human() { su agos -s /bin/sh -c "export HOME=/home/agos LC_ALL=C.UTF-8; $1"; }
fail() { echo "ОШИБКА: $*"; exit 1; }
want() { case "$1" in *"$2"*) echo "ок: $2" ;; *) fail "нет «$2» в ответе: $1" ;; esac; }

mkdir -p /run/agos
as_human 'mkdir -p ~/Агенты ~/.agents/skills/мой ~/Документы; echo "Отвечай стихами" > ~/.agents/AGENTS.md; echo тайна > ~/Документы/секрет
	printf -- "---\nname: мой\n---\n" > ~/.agents/skills/мой/SKILL.md'
as_human 'agos-code install claude && agos-code install codex' > /tmp/install.log 2>&1 || { tail -5 /tmp/install.log; fail "программы не поставились"; }
want "$(as_human 'agos-code exec claude:Личный --version')" 'Claude Code'
want "$(as_human 'agos-code exec codex:Личный --version')" 'codex-cli'
want "$(as_human 'agos-code limits codex:Личный' 2>&1 || true)" 'вход не сделан'
# Вход AgOS просит у самих программ. Команды переименуют: человек увидит это здесь, а не на своём экране.
want "$(as_human 'agos-code exec claude:Личный auth status' 2>&1 || true)" '"loggedIn": false'
want "$(as_human 'agos-code exec claude:Личный auth login --help')" 'Claude subscription (default)'
want "$(as_human 'agos-code exec codex:Личный login status' 2>&1 || true)" 'Not logged in'
want "$(as_human 'agos-code exec codex:Личный login --help')" 'codex login'

# Та же песочница, но внутри оболочка вместо программы.
mkdir -p /tmp/shim
cat > /tmp/shim/bwrap <<'S'
#!/bin/sh
n=$#
while [ "$n" -gt 0 ]; do
	word=$1; shift; n=$((n - 1))
	case "$word" in /opt/agent/claude) word=/bin/sh ;; esac
	set -- "$@" "$word"
done
exec /usr/bin/bwrap "$@"
S
chmod -R a+rX /tmp/shim; chmod +x /tmp/shim/bwrap
inside() { as_human "PATH=/tmp/shim:\$PATH agos-code exec claude:Личный -c '$1'" 2>&1 || true; }

want "$(inside 'cat ~/.claude/CLAUDE.md; ls ~/.claude/skills')" 'Отвечай стихами'
want "$(inside 'ls ~/.claude/skills')" 'agos-game'
want "$(inside 'ls ~/.claude/skills')" 'мой'
want "$(inside 'pwd; touch проба && echo записал')" 'записал'
as_human 'rm ~/Агенты/проба'
want "$(inside 'cat ~/Документы/секрет || echo не видно')" 'не видно'
want "$(inside 'ls -A /home /home/agos')" 'Агенты'
case "$(inside 'ls -A /home/agos; ls ~/.local/share/agos')" in *Документы* | *accounts*) fail 'видно лишнее' ;; *) echo 'ок: чужих папок и других аккаунтов нет' ;; esac
want "$(inside 'echo x >> ~/.agents/AGENTS.md || echo правила закрыты')" 'правила закрыты'
want "$(inside 'touch /opt/agent/x || echo программа закрыта')" 'программа закрыта'
want "$(inside 'env | grep -c -i "wayland\|dbus\|xdg_runtime" || echo чисто')" 'чисто'
want "$(inside 'bash --version; git --version; curl --version')" 'curl '

# Журнал: обе программы сами читают свой хук из /etc, а без службы прав команда останавливается.
want "$(inside 'cat /etc/claude-code/managed-settings.json')" 'agos-code told'
want "$(inside 'echo "{\"tool_name\":\"Bash\",\"tool_input\":{\"command\":\"ls\"}}" | agos-code told; echo код $?')" 'код 2'
hooks='{"method":"initialize","id":1,"params":{"clientInfo":{"name":"agos","title":"AgOS","version":"1"}}}
{"method":"initialized","params":{}}
{"method":"hooks/list","id":2,"params":{"cwds":["/home/agos/Агенты"]}}'
echo "$hooks" > /tmp/hooks.json
said=$(as_human '(cat /tmp/hooks.json; sleep 5) | agos-code exec codex:Личный app-server' 2>&1 || true)
want "$said" 'agos-code told'
want "$said" '"trustStatus":"managed"'

# Пределы подписки: Claude Code присылает их строке состояния.
said='{"model":{"display_name":"Claude"},"rate_limits":{"five_hour":{"used_percentage":23.5,"resets_at":4102444800},"seven_day":{"used_percentage":41.2,"resets_at":4102444800}}}'
echo "$said" > /home/agos/Агенты/said.json
want "$(inside 'agos-code status < said.json')" '5 часов: 24 %, неделя: 41 %'
want "$(as_human 'cat ~/.local/share/agos/code/accounts/claude/Личный/.agos-limits.json')" '"used":23.5'
want "$(as_human 'agos-code run claude:../x' 2>&1 </dev/null || true)" 'такого агента нет'
echo "Claude Code и Codex: всё проверено"
