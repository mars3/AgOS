#!/bin/bash
set -euo pipefail
docker run --rm -i --privileged alpine:3.25.1 sh -u <<'IN' 2>&1
apk update -q
echo "== intl"; apk info -a firefox-esr-intl | head -60; apk search -d firefox-esr | head -20; apk search 'firefox*' | grep -i -E 'ru|lang|l10n|en'; apk list 2>/dev/null | grep -i -E 'firefox|langpack' | head -40
apk add --no-cache -q firefox-esr firefox-esr-intl; apk info | grep -i firefox; find / -name '*.xpi' 2>/dev/null | head -150 | xargs -r ls -la | grep -E 'ru|kk|en-|total' ; find / -name '*.xpi' 2>/dev/null | wc -l
IN
