# ВРЕМЕННО: какой голос разборчивее.
import subprocess, sys, wave
from pathlib import Path
from piper_tts import PiperVoice, SynthesisConfig
out = Path(sys.argv[1]); out.mkdir(parents=True, exist_ok=True)
T = ["Открываю журнал за сегодня.", "Готово, громкость стала тише.", "Сегодня в Алматы солнечно и без ветра.",
     "Не получилось открыть страницу, проверьте подключение к интернету.", "Будильник зазвонит завтра утром.", "Я нашел три сайта на эту тему."]
for d in sys.argv[2:]:
    name = d.rsplit("-", 1)[1]
    v = PiperVoice.load(d + "/ru.onnx")
    for mode, n, c in (("a", 2, None), ("b", 1, SynthesisConfig(noise_scale=0.0, noise_w_scale=0.0)), ("c", 1, SynthesisConfig(length_scale=1.15))):
        for i, t in enumerate(T):
            for k in range(n):
                f = out / f"{name}-{mode}-{i}-{k}"
                with wave.open("/tmp/r.wav", "wb") as w: v.synthesize_wav(t, w, syn_config=c)
                subprocess.run(["ffmpeg", "-nostdin", "-v", "error", "-y", "-i", "/tmp/r.wav", "-ar", "16000", "-ac", "1", "-f", "s16le", f"{f}.raw"], check=True)
                Path(f"{f}.txt").write_text(t)
