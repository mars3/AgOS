# Терминал AgOS: приглашение, цвета и две строки подсказки. Подключает /etc/profile.
if [ -n "$BASH_VERSION" ]; then
	if [ "$(id -u)" = 0 ]; then
		PS1='\[\e[1;31m\]root\[\e[0m\] \[\e[1;34m\]\w\[\e[0m\] # '
	else
		PS1='\[\e[1;33m\]\u\[\e[0m\] \[\e[1;34m\]\w\[\e[0m\] $ '
	fi
	HISTCONTROL=ignoreboth HISTSIZE=5000
fi
alias ls='ls --color=auto' ll='ls -la' grep='grep --color=auto'
export EDITOR=${EDITOR:-nano}
if [ -n "$AGOS_TERMINAL" ]; then
	unset AGOS_TERMINAL
	echo 'Это сама система. Права root: sudo КОМАНДА или sudo -i, пароль как при включении.'
	echo 'Программы из Ubuntu: agos-program find СЛОВО, потом sudo agos-program add ИМЯ. Системные пакеты Alpine: sudo apk.'
	echo
fi
