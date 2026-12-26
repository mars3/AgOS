#!/bin/sh
# Собирает библиотеку Piper и данные espeak-ng для русского. Запускается внутри Alpine:
#   tts/piper.sh КУДА
# Нужны git cmake samurai g++ onnxruntime-dev. Исходники закреплены номером коммита,
# espeak-ng и остальное закрепляет сам Piper в libpiper/CMakeLists.txt.
set -eu
out=$1
COMMIT=$(sed -n 's/^COMMIT=//p' "$(dirname "$0")/piper.version")
[ "$(cat "$out/version" 2>/dev/null)" = "$COMMIT" ] && exit 0

src=$out.src
rm -rf "$src" "$out"
mkdir -p "$src" "$out/lib"
cd "$src"
git init -q
git fetch -q --depth 1 https://github.com/OHF-Voice/piper1-gpl "$COMMIT"
git -c advice.detachedHead=false checkout -q FETCH_HEAD
cmake -G Ninja -S libpiper -B b -DCMAKE_BUILD_TYPE=Release -DCMAKE_INSTALL_PREFIX="$src/i" > cmake.log 2>&1 || { tail -50 cmake.log; exit 1; }
cmake --build b > build.log 2>&1 || { tail -50 build.log; exit 1; }
cmake --install b > /dev/null
find i -name 'libpiper.so*' -exec cp {} "$out/lib/libpiper.so" \;
strip "$out/lib/libpiper.so"

# Из всех языков нужны русский и английский: иностранные слова espeak-ng читает по-английски.
data=$(find i -type d -name espeak-ng-data)
mkdir -p "$out/espeak-ng-data/lang/zle" "$out/espeak-ng-data/lang/gmw"
for f in phontab phonindex phondata intonations ru_dict en_dict lang/zle/ru lang/gmw/en lang/gmw/en-US; do
	cp "$data/$f" "$out/espeak-ng-data/$f"
done
cp COPYING "$out/COPYING"
# GPL требует сказать, откуда взять исходники именно этой сборки.
{
	echo "agos-tts: https://github.com/mars3/AgOS, папка tts/"
	echo "libpiper: https://github.com/OHF-Voice/piper1-gpl, коммит $COMMIT"
	echo "espeak-ng и другие части libpiper закреплены в libpiper/CMakeLists.txt того же коммита"
} > "$out/SOURCE"
cd /
rm -rf "$src"
echo "$COMMIT" > "$out/version"
