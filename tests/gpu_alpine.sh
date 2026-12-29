#!/bin/bash
# Закрытый драйвер NVIDIA под Alpine (ADR 0040): собирается, и все его библиотеки
# открываются из обычных программ musl. Самой видеокарты здесь нет. Нужен Docker.
set -euo pipefail
cd "$(dirname "$0")/.."
python3 tests/test_gpu.py
OUT=$PWD/.build/gpu
mkdir -p "$OUT/cache"
gcc -shared -fPIC -O2 -o "$OUT/glibc_lib.so" tests/gpu/glibc_lib.c
kernel=$(awk '$1 == "linux-lts" { print $2 }' packages.lock)
docker run --rm -i --privileged -e KERNEL="$kernel" -v "$PWD:/repo:ro" -v "$OUT:/out" alpine:3.25.1 sh -eu < tests/gpu_inside.sh
