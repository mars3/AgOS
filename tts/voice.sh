#!/bin/bash
# Скачивает голос озвучки и печатает папку с ним: ru.onnx, ru.onnx.json, MODEL_CARD.
#   tts/voice.sh КУДА
# «Наташу» выбрал Марс (2026-12-26). Голос меняется одной строкой VOICE. Лицензии: denis CC0; dmitri CC0, обучен поверх hifi_tts (CC BY 4.0);
# natasha CC BY 4.0. Версия v1.0.0 тех же голосов обучена на данных без ясной лицензии, её не брать.
set -euo pipefail

VOICE=natasha
REVISION=6992629d6fdfcf57cbf19cae34e747a532a390f6
sums() {
	case "$VOICE" in
	denis) set -- 879bc365cb14d1380e3f5ed6044162ccf54c99f6161871569b7f830aec3ce841 5891b94580ae739a8cdc5d17591db6800333f85164d13599aca893883d99b9eb 917110d5056810771fd3daea2644bbadf1341816b7631f2043b33be245903432 ;;
	dmitri) set -- 9ed9941bac7373f2ec1be36627e0e71a349a59ca5522d4363fd50701db05193a c3741c9c1558fc38e902fd80d39155c32a7d019d7d17e3a43eac66b7bd3fbe09 4da875aca6642bd96f0327705e874cbbcc44bc1790ee1d08b3fc0eb266523e5d ;;
	natasha) set -- e8b6fda373e043e0e45d806c92eb782aec3b92e7c04633f44eecde6cd9538b7e f3d579337ceba34873c7ef473c522eb83d00587e09863b7991afdc886846e64c eea51aef83f0028269e885d3552bbfcbcfa89426b2ee7f4fd39a322c568cc5a6 ;;
	esac
	printf '%s  %s\n' "$1" ru.onnx "$2" ru.onnx.json "$3" MODEL_CARD
}

dir=$1/voice-$VOICE
mkdir -p "$dir"
if ! sums | (cd "$dir" && sha256sum -c --quiet) >/dev/null 2>&1; then
	url=https://huggingface.co/rhasspy/piper-voices/resolve/$REVISION/ru/ru_RU/$VOICE/medium
	curl -fsSL --retry 3 -o "$dir/ru.onnx" "$url/ru_RU-$VOICE-medium.onnx"
	curl -fsSL --retry 3 -o "$dir/ru.onnx.json" "$url/ru_RU-$VOICE-medium.onnx.json"
	curl -fsSL --retry 3 -o "$dir/MODEL_CARD" "$url/MODEL_CARD"
	sums | (cd "$dir" && sha256sum -c --quiet) >&2
fi
echo "$dir"
