#!/bin/bash
# Удаляет сборку. Сначала снимает подключения внутри .build, чтобы удаление
# не ушло по ним в репозиторий. Пакеты в .packages не трогает.
set -euo pipefail

AGOS_ROOT=$(cd "$(dirname "$0")/.." && pwd)
cd "$AGOS_ROOT"
# shellcheck source=build/common.sh
. build/common.sh

drop_mounts "$AGOS_ROOT/.build"
rm -rf "$AGOS_ROOT/.build" "$AGOS_ROOT/build/out"
