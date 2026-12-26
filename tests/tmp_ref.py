# ВРЕМЕННО: те же фразы тем же голосом через Python.
import subprocess, sys, wave
from pathlib import Path
import onnxruntime as ort
from piper_tts import PiperVoice
model, out = sys.argv[1], Path(sys.argv[2]); out.mkdir(parents=True, exist_ok=True)
T = ["Открываю журнал за сегодня.", "Готово, громкость стала тише.", "Сегодня в Алматы солнечно и без ветра."]
v = PiperVoice.load(model)
o = ort.SessionOptions(); o.graph_optimization_level = ort.GraphOptimizationLevel.ORT_ENABLE_BASIC
basic = ort.InferenceSession(model, o, providers=["CPUExecutionProvider"])
full = v.session
print("ВЕРСИЯ onnxruntime", ort.__version__, "конфиг", v.config)
for i, t in enumerate(T, 1):
    for p in v.phonemize(t): print("ID python", i, *v.phonemes_to_ids(p))
    for name, s in (("full", full), ("basic", basic)):
        v.session = s
        for n in range(3):
            f = out / f"ru{i}{name}{n}"
            with wave.open("/tmp/r.wav", "wb") as w: v.synthesize_wav(t, w)
            subprocess.run(["ffmpeg", "-nostdin", "-v", "error", "-y", "-i", "/tmp/r.wav", "-ar", "16000", "-ac", "1", "-f", "s16le", f"{f}.raw"], check=True)
            Path(f"{f}.txt").write_text(t)
