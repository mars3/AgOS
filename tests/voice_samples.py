"""Образцы голосов Piper и Silero на одних фразах. Временный файл для выбора голоса."""
import json, os, resource, sys, time, urllib.request, wave
from pathlib import Path

OUT = Path("samples"); OUT.mkdir(exist_ok=True)
TEXT = {
    "short": "Готово. Браузер открыт, громкость тридцать процентов.",
    "talk": "Завтра в Алматы минус пять, днём пройдёт снег. Выезжайте пораньше: дорога займёт около сорока минут. Поставить будильник на семь утра?",
}
KK = {"kk": "Сәлеметсіз бе! Ертең Алматыда қар жауады. Оятқышты сағат жетіге қояйын ба?"}
rows = []

def note(name, wav, took, **more):
    with wave.open(str(wav)) as w:
        sec = w.getnframes() / w.getframerate()
    rows.append(dict(name=name, file=wav.name, seconds=round(sec, 2), took=round(took, 2), factor=round(took / sec, 3), rss_mb=resource.getrusage(resource.RUSAGE_SELF).ru_maxrss // 1024, **more))
    print(rows[-1], flush=True)

def piper():
    from piper import PiperVoice
    base = "https://huggingface.co/rhasspy/piper-voices/resolve/main/"
    for path in ["ru/ru_RU/denis/medium/ru_RU-denis-medium", "ru/ru_RU/dmitri/medium/ru_RU-dmitri-medium", "ru/ru_RU/natasha/medium/ru_RU-natasha-medium", "kk/kk_KZ/issai/high/kk_KZ-issai-high"]:
        name = path.split("/")[-1]
        for ext in (".onnx", ".onnx.json"):
            urllib.request.urlretrieve(base + path + ext, name + ext)
        t = time.time(); v = PiperVoice.load(name + ".onnx"); load = time.time() - t
        for key, text in (KK if "kk_" in name else TEXT).items():
            wav = OUT / f"piper-{name}-{key}.wav"
            t = time.time()
            with wave.open(str(wav), "wb") as w:
                v.synthesize_wav(text, w)
            note(name, wav, time.time() - t, load=round(load, 2), mb=os.path.getsize(name + ".onnx") >> 20)

def silero():
    import torch
    torch.set_num_threads(4)
    from silero_stress import load_accentor
    stress = load_accentor()
    def load(lang, model):
        t = time.time()
        m, _ = torch.hub.load("snakers4/silero-models", "silero_tts", language=lang, speaker=model, trust_repo=True)
        print(model, "загрузка", round(time.time() - t, 1), m.speakers, flush=True)
        return m
    def say(m, model, who, key, text):
        wav = OUT / f"silero-{model}-{who}-{key}.wav"
        t = time.time()
        a = m.apply_tts(text=text, speaker=who, sample_rate=48000)
        took = time.time() - t
        with wave.open(str(wav), "wb") as w:
            w.setnchannels(1); w.setsampwidth(2); w.setframerate(48000)
            w.writeframes((a.clamp(-1, 1) * 32767).short().numpy().tobytes())
        note(f"{model}/{who}", wav, took)
    m = load("ru", "v5_6_ru")
    for who in ("xenia", "eugene"):
        for k, x in TEXT.items(): say(m, "v5_6_ru", who, k, x)
    m = load("ru", "v5_cis_base")
    for k, x in TEXT.items():
        s = stress(x); print(s)
        for who in [s for s in m.speakers if s.startswith("ru_")]:
            say(m, "v5_cis_base", who, k, s)
    m = load("ru", "v5_cis_base_nostress")
    for who in ("kaz_zhadyra", "kaz_zhazira"):
        say(m, "v5_cis_base_nostress", who, "kk", KK["kk"])

try:
    {"piper": piper, "silero": silero}[sys.argv[1]]()
finally:
    (OUT / f"{sys.argv[1]}.json").write_text(json.dumps(rows, ensure_ascii=False, indent=1))
