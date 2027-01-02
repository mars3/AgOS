#!/bin/bash
# Локальная модель и ИИ-служба в образе (ADR 0017).
# Вызывается из build/image.sh после build/voice.sh и build/control.sh: оттуда нужны
# voice/src/peer.rs и исходники control/ и broker/.
set -euo pipefail

AGOS_ROOT=$(cd "$(dirname "$0")/.." && pwd)
cd "$AGOS_ROOT"
# shellcheck source=build/common.sh
. build/common.sh

TOOL="$AGOS_ROOT/.build/alpine"
ROOTFS="$TOOL/work/rootfs"
MODELS="$TOOL/work/models"

echo "agos: языковая модель"
weights=$(build/model.sh .packages)
# Как и модель диктовки, едет в разделе agos-models (ADR 0016). Описание
# переносится последним: пока его нет, служба считает, что модели нет.
install -D -m 0644 "$weights" "$MODELS/llm/$(basename "$weights")"
install -m 0644 agent/LICENSES/Qwen3.5-Apache-2.0.txt "$MODELS/llm/LICENSE.txt"
install -m 0644 agent/model.json "$MODELS/llm/model.json"
(cd "$MODELS" && sha256sum "llm/$(basename "$weights")" llm/LICENSE.txt llm/model.json) >> "$ROOTFS/usr/share/agos/models.sha256"

echo "agos: ИИ-служба"
tool_sh "apk add --no-cache cargo"
mkdir -p "$TOOL/agent"
rm -rf "$TOOL/agent/src"
cp -r agent/Cargo.toml agent/Cargo.lock agent/src agent/usual.json agent/exam.json agent/models.json "$TOOL/agent/"
tool_sh "cd /agent && CARGO_HOME=/shell/cargo cargo build --release --locked"
install -D -m 0755 -t "$ROOTFS/usr/libexec" "$TOOL/agent/target/release/"{agos-llm,agos-models,agos-learn,agos-agent,agos-yield,agos-warm}
install -m 0755 "$TOOL/agent/target/release/agos-ask" "$TOOL/agent/target/release/agos" "$ROOTFS/usr/bin/"
for skill in agent/skills/*/SKILL.md; do
	install -D -m 0644 "$skill" "$ROOTFS/usr/share/agos/skills/$(basename "$(dirname "$skill")")/SKILL.md"
done
install -m 0755 agent/openrc/agos-llm "$ROOTFS/etc/init.d/agos-llm"
install -m 0755 agent/openrc/agos-models "$ROOTFS/etc/init.d/agos-models"
# Самообучение (ADR 0043). Без программы обучения служба только отвечает, что её ещё нет.
install -m 0755 agent/openrc/agos-learn "$ROOTFS/etc/init.d/agos-learn"
# Что ещё можно скачать (ADR 0032). Самих этих моделей в образе нет.
install -D -m 0644 agent/learn.py "$ROOTFS/usr/share/agos/learn.py"
install -D -m 0755 agent/agos-train "$ROOTFS/usr/libexec/agos-train"
install -D -m 0644 agent/models.json "$ROOTFS/usr/share/agos/llm-models.json"
install -m 0755 agent/openrc/agos-agent "$ROOTFS/etc/init.d/agos-agent"
install -m 0755 agent/openrc/agos-warm "$ROOTFS/etc/init.d/agos-warm"

for name in agos-llm agos-models agos-agent; do
	chroot "$ROOTFS" /usr/sbin/addgroup -S "$name"
	chroot "$ROOTFS" /usr/sbin/adduser -S -D -H -h /var/empty -s /sbin/nologin -G "$name" "$name"
done
