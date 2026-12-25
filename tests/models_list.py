"""Список моделей для tests/models_inside.sh: настоящая 2B под видом скачиваемой, две подделки и слишком большая."""
import json
import pathlib
import sys

README = {"source": "https://raw.githubusercontent.com/mars3/AgOS/0e83729238c4f34c8821843abd50447b5286d196/README.md",
          "size_bytes": 7765, "sha256": "d87016ffa5ed67d2292cae49268712929e87f0b049d64ce34feb0302c93be77d"}
real = json.loads((pathlib.Path(__file__).parent.parent / "agent/model.json").read_text())
real = {k: real[k] for k in ("source", "size_bytes", "sha256")}


def model(id, **other):
    return {"id": id, "name": id.capitalize(), "about": "", "file": "w.gguf", "license": "", "min_ram_mb": 1, "min_cores": 1, **other}


json.dump([
    model("good", **(README if "--no-model" in sys.argv else real)),
    model("other", **README),
    model("broken", **{**README, "sha256": "0" * 64}),
    model("huge", **{**README, "min_ram_mb": 99_999_999}),
], sys.stdout)
