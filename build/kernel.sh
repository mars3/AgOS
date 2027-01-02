#!/bin/bash
# Своё ядро (ADR 0074). Вызывается из build/image.sh после того, как встали пакеты.
set -euo pipefail
cd "$(dirname "$0")/.."

ROOTFS=${ROOTFS:-.build/alpine/work/rootfs}

install -D -m 0755 kernel/agos-kernel "$ROOTFS/usr/sbin/agos-kernel"
# Настройки заводского ядра: с них начинается своё. /boot в копию системы не попадает.
set -- "$ROOTFS"/boot/config-*
[ -f "$1" ] || { echo "agos: нет настроек ядра в /boot" >&2; exit 1; }
install -D -m 0644 "$1" "$ROOTFS/usr/share/agos/kernel/config"
