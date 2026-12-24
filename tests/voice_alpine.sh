#!/bin/bash
# Диктовка собирается и проверяется на той же Alpine, что и образ. Нужен Docker.
# С параметром --model скачивает модель (252 МиБ) и распознаёт синтезированную речь (Piper, из PyPI).
set -euo pipefail
cd "$(dirname "$0")/.."

ALPINE=alpine:3.25.1
CACHE=${AGOS_VOICE_CACHE:-$PWD/.build/voice}
MODEL=ggml-small-q8_0.bin
MODEL_SHA=49c8fb02b65e6049d5fa6c04f81f53b867b5ec9540406812c643f177317f779f
mkdir -p "$CACHE/cargo" "$CACHE/target"

if [ "${1:-}" = --model ]; then
	if ! echo "$MODEL_SHA  $CACHE/$MODEL" | sha256sum -c --quiet 2>/dev/null; then
		curl -fL --retry 3 -o "$CACHE/$MODEL" "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/$MODEL"
		echo "$MODEL_SHA  $CACHE/$MODEL" | sha256sum -c
	fi

	# Речь для проверки читает Piper: espeak-ng по-русски звучит так, что модель его не понимает.
	# Piper и его голоса нужны только здесь, в систему они не входят.
	python3 -m venv "$CACHE/piper"
	"$CACHE/piper/bin/pip" install -q piper-tts==1.9.2
	rm -rf "$CACHE/speech"
	mkdir "$CACHE/speech"
	voice() {
		local url=https://huggingface.co/rhasspy/piper-voices/resolve/v1.0.0/$1/$2.onnx
		[ -s "$CACHE/$2.onnx" ] || curl -fsSL --retry 3 -o "$CACHE/$2.onnx" "$url"
		[ -s "$CACHE/$2.onnx.json" ] || curl -fsSL --retry 3 -o "$CACHE/$2.onnx.json" "$url.json"
	}
	voice ru/ru_RU/irina/medium ru_RU-irina-medium
	voice en/en_US/lessac/medium en_US-lessac-medium
	say() {
		echo "$3" > "$CACHE/speech/$1.txt"
		"$CACHE/piper/bin/piper" -m "$CACHE/$2.onnx" -f "$CACHE/speech/$1.wav" -i "$CACHE/speech/$1.txt"
	}
	say ru1 ru_RU-irina-medium "Покажи журнал за сегодня."
	say ru2 ru_RU-irina-medium "Отмени последнее действие."
	say ru3 ru_RU-irina-medium "Проверь обновления системы."
	say ru4 ru_RU-irina-medium "Сделай звук тише."
	say en1 en_US-lessac-medium "Show me the list of files."
fi

# SYS_ADMIN нужен распознавателю, чтобы уйти из сети, как на настоящей системе.
# SYS_PTRACE нужен только тесту: он смотрит, в какой сети остался чужой процесс.
docker run --rm -i --cap-add SYS_ADMIN --cap-add SYS_PTRACE --security-opt seccomp=unconfined --security-opt apparmor=unconfined \
	-v "$PWD/voice:/src:ro" -v "$CACHE:/cache" \
	-e CARGO_HOME=/cache/cargo -e CARGO_TARGET_DIR=/cache/target -e WITH_MODEL="${1:-}" \
	"$ALPINE" sh -eu <<'IN'
apk add --no-cache -q cargo pkgconf whisper.cpp-dev libggml-dev libggml-cpu alsa-utils ffmpeg
apk list -I 2>/dev/null | grep -E '^(whisper.cpp-libs|libggml|libggml-cpu|alsa-utils|rust)-[0-9]'
cd /src
cargo build --release --locked
cargo test --locked

# Звуковой карты здесь нет: настоящий arecord должен дать понятную ошибку, а не зависнуть.
export XDG_RUNTIME_DIR=/tmp
/cache/target/release/agos-voice &
sleep 1
answer=$(echo | /cache/target/release/agos-voice try ru | tail -n 1)
echo "без звуковой карты: $answer"
[ "$answer" = "error no-mic" ]

if [ "$WITH_MODEL" = --model ]; then
	chmod a+r /cache/ggml-small-q8_0.bin
	for wav in /cache/speech/*.wav; do
		ffmpeg -nostdin -v error -y -i "$wav" -ar 16000 -ac 1 -f s16le "${wav%.wav}.raw"
	done
	AGOS_TEST_MODEL=/cache/ggml-small-q8_0.bin AGOS_TEST_SPEECH=/cache/speech AGOS_TEST_WRONG=1 \
		cargo test --release --locked --test dictation real_model -- --ignored --nocapture
fi
IN
