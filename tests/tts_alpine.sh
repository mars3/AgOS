#!/bin/bash
# Озвучка собирается и проверяется на той же Alpine, что и образ. Нужен Docker.
# Настоящий голос читает фразы, а распознавание речи из voice/ проверяет, что слова разборчивы.
set -euo pipefail
cd "$(dirname "$0")/.."

ALPINE=alpine:3.25.1
CACHE=${AGOS_TTS_CACHE:-$PWD/.build/tts}
MODEL=ggml-small-q8_0.bin
MODEL_SHA=49c8fb02b65e6049d5fa6c04f81f53b867b5ec9540406812c643f177317f779f
mkdir -p "$CACHE/cargo" "$CACHE/target" "$CACHE/voice-target"
if ! echo "$MODEL_SHA  $CACHE/$MODEL" | sha256sum -c --quiet 2>/dev/null; then
	curl -fsSL --retry 3 -o "$CACHE/$MODEL" "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/$MODEL"
	echo "$MODEL_SHA  $CACHE/$MODEL" | sha256sum -c
fi
voice=$(tts/voice.sh "$CACHE")
python3 -m venv "$CACHE/v" && "$CACHE/v/bin/pip" install -q piper-tts==1.9.2 && mkdir -p "$CACHE/ref"
i=0; for t in 'Открываю журнал за сегодня.' 'Готово, громкость стала тише.' 'Сегодня в Алматы солнечно и без ветра.' 'Я нашел три сайта на эту тему.' 'Будильник зазвонит завтра утром. Спокойной ночи!'; do i=$((i+1)); echo "$t" > "$CACHE/ref/ru${i}ref.txt"; "$CACHE/v/bin/piper" -m "$voice/ru.onnx" -f /tmp/r.wav -i "$CACHE/ref/ru${i}ref.txt"; ffmpeg -nostdin -v error -y -i /tmp/r.wav -ar 16000 -ac 1 -f s16le "$CACHE/ref/ru${i}ref.raw" || python3 -c "print('нет ffmpeg')"; done

# SYS_ADMIN нужен службам, чтобы уйти из сети, как на настоящей системе.
docker run --rm -i --cap-add SYS_ADMIN --cap-add SYS_PTRACE --security-opt seccomp=unconfined --security-opt apparmor=unconfined \
	-v "$PWD:/src:ro" -v "$CACHE:/cache" -e CARGO_HOME=/cache/cargo -e VOICE="/cache/$(basename "$voice")" \
	"$ALPINE" sh -eu <<'IN'
apk add --no-cache -q git cmake samurai g++ onnxruntime-dev cargo pkgconf whisper.cpp-dev libggml-dev libggml-cpu alsa-utils socat ffmpeg
/src/tts/piper.sh /cache/piper
cd /src/tts
export CARGO_TARGET_DIR=/cache/target PIPER_LIB=/cache/piper/lib
cargo test --locked --lib
cargo build --release --locked

# Дальше всё как в образе: те же места, пользователи и служба от root.
install -D -t /usr/share/agos/voice "$VOICE/ru.onnx" "$VOICE/ru.onnx.json"
cp -r /cache/piper/espeak-ng-data /usr/share/agos/voice/
install /cache/piper/lib/libpiper.so /usr/lib/libpiper.so
install -D /cache/target/release/agos-tts /usr/libexec/agos-tts
du -sh /usr/share/agos/voice /usr/lib/libpiper.so
adduser -S -D -H -s /sbin/nologin agos-tts
addgroup -S agos-tts
adduser -D agos
mkdir -p /run/agos
/usr/libexec/agos-tts &
for _ in $(seq 50); do [ -S /run/agos/tts.sock ] && break; sleep 0.2; done

pid=$(pidof agos-tts)
grep -E '^(Uid|CapEff|VmRSS)' /proc/$pid/status
grep -q "^Uid:.$(id -u agos-tts).$(id -u agos-tts)" /proc/$pid/status
grep -q '^CapEff:.0000000000000000' /proc/$pid/status
[ "$(grep -c : /proc/$pid/net/dev)" = 1 ]

say() {
	printf '%s' "$1" | su -s /bin/sh agos -c 'socat -t 120 - UNIX-CONNECT:/run/agos/tts.sock'
}
# Чужой пользователь ответа не получает.
[ -z "$(printf 'Привет.' | socat -t 5 - UNIX-CONNECT:/run/agos/tts.sock 2>/dev/null | head -c 5)" ]

dir=/cache/speech
rm -rf $dir; mkdir $dir
now() {
	awk '{print int($1 * 1000)}' /proc/uptime
}
one() {
	began=$(now)
	say "$2" > /tmp/out
	took=$(($(now) - began))
	{ read -r rate; ffmpeg -nostdin -v error -f s16le -ar "$rate" -ac 1 -i pipe:0 -ar 16000 -ac 1 -f s16le $dir/$1.raw; } < /tmp/out
	echo "$3" > $dir/$1.txt
	echo "$1: готово за $took мс, звука $(($(stat -c %s $dir/$1.raw) / 32)) мс"
}
one ru1 'Открываю журнал за сегодня.' 'Открываю журнал за сегодня.'
one ru2 '**Готово**, громкость стала тише.' 'Готово, громкость стала тише.'
one ru3 'Сегодня в Алматы солнечно и без ветра.' 'Сегодня в Алматы солнечно и без ветра.'
one ru4 'Я нашёл [три сайта](https://example.com) на эту тему.' 'Я нашел три сайта на эту тему.'
one ru5 'Будильник зазвонит завтра утром. Спокойной ночи!' 'Будильник зазвонит завтра утром. Спокойной ночи!'
# ВРЕМЕННО: что мешает распознаванию
for f in $dir/ru?.raw; do
	b=${f%.raw}
	ffmpeg -nostdin -v error -f s16le -ar 16000 -ac 1 -i $f -af 'adelay=500,apad=pad_dur=0.5' -f s16le ${b}pad.raw; cp $b.txt ${b}pad.txt
	ffmpeg -nostdin -v error -f s16le -ar 16000 -ac 1 -i $f -af 'volume=2.5,adelay=500,apad=pad_dur=0.5' -f s16le ${b}vol.raw; cp $b.txt ${b}vol.txt
	ffmpeg -nostdin -f s16le -ar 16000 -ac 1 -i $f -af volumedetect -f null - 2>&1 | grep max_volume
done
cp /cache/ref/* $dir/
grep VmHWM /proc/$pid/status

cd /src/voice
export CARGO_TARGET_DIR=/cache/voice-target
AGOS_TEST_MODEL=/cache/ggml-small-q8_0.bin AGOS_TEST_SPEECH=$dir AGOS_TEST_WRONG=99 \
	cargo test --release --locked --test dictation real_model -- --ignored --nocapture
IN
