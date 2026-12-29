# Агент ключа из TPM для этого сеанса (ADR 0060).
if [ -e "$HOME/.ssh/id_agos.tpm" ] && [ -n "${XDG_RUNTIME_DIR:-}" ]; then
	export SSH_AUTH_SOCK="$XDG_RUNTIME_DIR/ssh-tpm-agent.sock"
	[ -S "$SSH_AUTH_SOCK" ] || (ssh-tpm-agent -l "$SSH_AUTH_SOCK" > /dev/null 2>&1 &)
fi
