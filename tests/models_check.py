"""Список моделей на huggingface.co тот же, что записан в agent/models.json: версия, размер, sha256.

Модель без суммы: печатает, что записать, и завершается с ошибкой, как `make lock-check`.
"""
import json
import pathlib
import sys
import urllib.error
import urllib.request

LIST = pathlib.Path(__file__).parent.parent / "agent/models.json"
SITE = "https://huggingface.co"


def ask(path):
    with urllib.request.urlopen(f"{SITE}/api/models/{path}", timeout=60) as answer:
        return json.load(answer)


def main():
    models, bad = json.loads(LIST.read_text()), False
    for m in models:
        repo = f"unsloth/{m['file'].split('-UD-')[0]}-GGUF"
        try:
            # Записанная версия, а если её ещё нет, то последняя.
            version = m["source"].split("/resolve/")[1].split("/")[0] if m["source"] else ask(repo)["sha"]
            files = {f["path"]: f for f in ask(f"{repo}/tree/{version}") if f.get("lfs")}
        except urllib.error.HTTPError as e:
            print(f"{repo}: {e}")
            bad = True
            continue
        found = files.get(m["file"])
        if not found:
            print(f"{repo}: нет {m['file']}, есть {sorted(files)}")
            bad = True
            continue
        now = {**m, "source": f"{SITE}/{repo}/resolve/{version}/{m['file']}", "size_bytes": found["size"], "sha256": found["lfs"]["oid"]}
        if now != m:
            bad = True
            print("ЗАПИСАТЬ", json.dumps({k: now[k] for k in ("id", "source", "size_bytes", "sha256")}))
        else:
            print(m["id"], "на месте,", found["size"], "байт")
    sys.exit(bad)


main()
