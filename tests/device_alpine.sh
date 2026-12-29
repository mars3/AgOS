#!/bin/sh
# То, что в образе делают busybox и пакеты Alpine (ADR 0048): пакеты есть,
# программы собираются под musl, agos-device работает с busybox ip.
# Запускается в контейнере alpine с --privileged, исходники в /src только для чтения.
set -eu

apk add --no-cache nftables wireguard-tools-wg openssh-client-default cargo go > /dev/null

cp -r /src/peer /tmp/peer
(cd /tmp/peer && cargo build --release --locked)
(cd /tmp/peer/tpm && CGO_ENABLED=0 GOTOOLCHAIN=local GOFLAGS=-mod=readonly go build -o /tmp/tpm-out/ \
	github.com/foxboron/ssh-tpm-agent/cmd/ssh-tpm-agent \
	github.com/foxboron/ssh-tpm-agent/cmd/ssh-tpm-keygen \
	github.com/foxboron/ssh-tpm-agent/cmd/ssh-tpm-add)
ls -l /tmp/peer/target/release/agos-link /tmp/tpm-out

root=/tmp/root
mkdir -p $root/usr/sbin
cp /src/build/files/device/agos-device $root/usr/sbin/
tool=$root/usr/sbin/agos-device
case "$(readlink -f "$(command -v ip)")" in */busybox) ;; *) echo "ожидался ip из busybox"; exit 1 ;; esac

nft -f /src/build/files/device/firewall.nft
$tool name alpine
$tool card
other=$(wg genkey | wg pubkey)
$tool add "agos1 other $other 192.0.2.7:51820"
$tool share on
ip -6 addr show dev agos0 | grep -q fd61:676f:7300 || { echo "нет адреса туннеля"; exit 1; }
wg show agos0 | grep -q "$other" || { echo "нет устройства в туннеле"; exit 1; }
nft list chain inet agos peers | grep -q 51820 || { echo "порт не открыт"; exit 1; }
$tool remove other
! ip link show agos0 > /dev/null 2>&1 || { echo "туннель остался без устройств"; exit 1; }
! nft list chain inet agos peers | grep -q 51820 || { echo "порт остался открыт"; exit 1; }
echo "agos: busybox и пакеты Alpine подходят"
