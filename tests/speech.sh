#!/bin/bash
# Фраза для проверки диктовки в build/out/speech.wav. Читает Piper: в систему он не входит.
set -euo pipefail
cd "$(dirname "$0")/.."

dir=.build/speech
voice=ru_RU-irina-medium
url=https://huggingface.co/rhasspy/piper-voices/resolve/v1.0.0/ru/ru_RU/irina/medium
mkdir -p "$dir" build/out
python3 -m venv "$dir/piper"
"$dir/piper/bin/pip" install -q piper-tts==1.9.2
for f in $voice.onnx $voice.onnx.json; do
	[ -s "$dir/$f" ] || curl -fsSL --retry 3 -o "$dir/$f" "$url/$f"
done
echo "Покажи журнал за сегодня." > "$dir/speech.txt"
"$dir/piper/bin/piper" -m "$dir/$voice.onnx" -f build/out/speech.wav -i "$dir/speech.txt"
