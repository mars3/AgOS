#!/bin/bash
# Диктовка в образе (ADR 0014): две программы, их службы и модель.
# Вызывается из build/image.sh, когда корень образа и пользователь agos уже есть.
set -euo pipefail

AGOS_ROOT=$(cd "$(dirname "$0")/.." && pwd)
cd "$AGOS_ROOT"
# shellcheck source=build/common.sh
. build/common.sh

TOOL="$AGOS_ROOT/.build/alpine"
ROOTFS="$TOOL/work/rootfs"
MODEL=ggml-small-q8_0.bin
MODEL_SHA=49c8fb02b65e6049d5fa6c04f81f53b867b5ec9540406812c643f177317f779f

echo "agos: модель распознавания"
mkdir -p .packages
if ! echo "$MODEL_SHA  .packages/$MODEL" | sha256sum -c --quiet 2>/dev/null; then
	curl -fL --retry 3 -o ".packages/$MODEL.partial" "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/$MODEL"
	echo "$MODEL_SHA  .packages/$MODEL.partial" | sha256sum -c
	mv ".packages/$MODEL.partial" ".packages/$MODEL"
fi
# Модель не входит в копию системы: она едет в разделе agos-models, а image/init переносит её
# на раздел данных и сверяет с этим списком (ADR 0016).
install -D -m 0644 ".packages/$MODEL" "$TOOL/work/models/whisper/$MODEL"
mkdir -p "$ROOTFS/usr/share/agos"
echo "$MODEL_SHA  whisper/$MODEL" > "$ROOTFS/usr/share/agos/models.sha256"

echo "agos: программы диктовки"
tool_sh "apk add --no-cache cargo pkgconf whisper.cpp-dev libggml-dev"
mkdir -p "$TOOL/voice"
rm -rf "$TOOL/voice/src"
cp -r voice/Cargo.toml voice/Cargo.lock voice/build.rs voice/src "$TOOL/voice/"
tool_sh "cd /voice && CARGO_HOME=/shell/cargo cargo build --release --locked"
install -D -m 0755 "$TOOL/voice/target/release/agos-stt" "$ROOTFS/usr/libexec/agos-stt"
install -m 0755 "$TOOL/voice/target/release/agos-voice" "$ROOTFS/usr/bin/agos-voice"
install -m 0755 build/files/agos-mic "$ROOTFS/usr/libexec/agos-mic"
install -m 0755 voice/openrc/agos-stt "$ROOTFS/etc/init.d/agos-stt"
install -m 0755 build/files/agos-voice "$ROOTFS/etc/init.d/agos-voice"
install -D -m 0644 voice/LICENSES/anarlog-MIT.txt "$ROOTFS/usr/share/licenses/agos-voice/anarlog-MIT.txt"
# Программа собрана с библиотеками корня сборки, а работать будет с теми, что в packages.lock.
chroot "$ROOTFS" /usr/bin/ldd /usr/libexec/agos-stt || die "agos-stt не сходится с библиотеками образа"

chroot "$ROOTFS" /usr/sbin/addgroup -S agos-stt
chroot "$ROOTFS" /usr/sbin/adduser -S -D -H -h /var/empty -s /sbin/nologin -G agos-stt agos-stt
chroot "$ROOTFS" /usr/sbin/addgroup agos audio
