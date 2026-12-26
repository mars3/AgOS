#!/bin/bash
# Озвучка ответов в образе (ADR 0034): служба agos-tts, библиотека Piper и голос.
# Вызывается из build/image.sh после build/voice.sh: оттуда нужен voice/src/peer.rs.
set -euo pipefail

AGOS_ROOT=$(cd "$(dirname "$0")/.." && pwd)
cd "$AGOS_ROOT"
# shellcheck source=build/common.sh
. build/common.sh

TOOL="$AGOS_ROOT/.build/alpine"
ROOTFS="$TOOL/work/rootfs"

echo "agos: голос"
voice=$(tts/voice.sh .packages)
install -D -m 0644 -t "$ROOTFS/usr/share/agos/voice" "$voice/ru.onnx" "$voice/ru.onnx.json"

echo "agos: озвучка"
tool_sh "apk add --no-cache git cmake samurai g++ onnxruntime-dev cargo"
mkdir -p "$TOOL/tts"
rm -rf "$TOOL/tts/src"
cp -r tts/Cargo.toml tts/Cargo.lock tts/build.rs tts/piper.sh tts/piper.version tts/src "$TOOL/tts/"
tool_sh "/tts/piper.sh /tts/piper"
tool_sh "cd /tts && PIPER_LIB=/tts/piper/lib CARGO_HOME=/shell/cargo cargo build --release --locked"
install -D -m 0755 "$TOOL/tts/target/release/agos-tts" "$ROOTFS/usr/libexec/agos-tts"
install -m 0755 "$TOOL/tts/piper/lib/libpiper.so" "$ROOTFS/usr/lib/libpiper.so"
cp -r "$TOOL/tts/piper/espeak-ng-data" "$ROOTFS/usr/share/agos/voice/"
install -m 0755 tts/openrc/agos-tts "$ROOTFS/etc/init.d/agos-tts"
install -D -m 0644 -t "$ROOTFS/usr/share/licenses/agos-tts" "$voice/MODEL_CARD" tts/VOICE.txt "$TOOL/tts/piper/COPYING" "$TOOL/tts/piper/SOURCE"
# Собрано с библиотеками корня сборки, а работать будет с теми, что в packages.lock.
chroot "$ROOTFS" /usr/bin/ldd /usr/libexec/agos-tts || die "agos-tts не сходится с библиотеками образа"

chroot "$ROOTFS" /usr/sbin/addgroup -S agos-tts
chroot "$ROOTFS" /usr/sbin/adduser -S -D -H -h /var/empty -s /sbin/nologin -G agos-tts agos-tts
