#!/bin/bash
# Диктовка собирается и проверяется на той же Alpine, что и образ. Нужен Docker.
# С параметром --model скачивает модель (252 МиБ) и распознаёт синтезированную речь.
set -euo pipefail
cd "$(dirname "$0")/.."

ALPINE=alpine:3.25.1
CACHE=${AGOS_VOICE_CACHE:-$PWD/.build/voice}
MODEL=ggml-small-q8_0.bin
MODEL_SHA=49c8fb02b65e6049d5fa6c04f81f53b867b5ec9540406812c643f177317f779f
mkdir -p "$CACHE/cargo" "$CACHE/target" "$CACHE/speech"

if [ "${1:-}" = --model ]; then
	if ! echo "$MODEL_SHA  $CACHE/$MODEL" | sha256sum -c --quiet 2>/dev/null; then
		curl -fL --retry 3 -o "$CACHE/$MODEL" "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/$MODEL"
		echo "$MODEL_SHA  $CACHE/$MODEL" | sha256sum -c
	fi
fi

# SYS_ADMIN нужен распознавателю, чтобы уйти из сети, как на настоящей системе.
# SYS_PTRACE нужен только тесту: он смотрит, в какой сети остался чужой процесс.
docker run --rm -i --cap-add SYS_ADMIN --cap-add SYS_PTRACE --security-opt seccomp=unconfined --security-opt apparmor=unconfined \
	-v "$PWD/voice:/src:ro" -v "$CACHE:/cache" \
	-e CARGO_HOME=/cache/cargo -e CARGO_TARGET_DIR=/cache/target -e WITH_MODEL="${1:-}" \
	"$ALPINE" sh -eu <<'IN'
apk add --no-cache -q cargo pkgconf whisper.cpp-dev libggml-dev libggml-cpu alsa-utils espeak-ng ffmpeg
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
	rm -rf /cache/speech/*
	say() {
		espeak-ng -v "$2" -s 130 -w /tmp/say.wav "$3"
		ffmpeg -nostdin -v error -i /tmp/say.wav -ar 16000 -ac 1 -f s16le "/cache/speech/$1.raw"
		echo "$3" > "/cache/speech/$1.txt"
	}
	say ru1 ru "Покажи журнал за сегодня"
	say ru2 ru "Отмени последнее действие"
	say ru3 ru "Проверь обновления системы"
	say en1 en-us "Show me the list of files"
	AGOS_TEST_MODEL=/cache/ggml-small-q8_0.bin AGOS_TEST_SPEECH=/cache/speech AGOS_TEST_WRONG=1 \
		cargo test --release --locked --test dictation real_model -- --ignored --nocapture
fi
IN
