"""Сжатая модель AgOS с выученным и без него: переняла ли вид ответа и не разучилась ли остальному."""
import json, urllib.request
from data import SYSTEM, sets

def ask(q, scale):
    body = {"messages": [{"role": "system", "content": SYSTEM}, {"role": "user", "content": q}], "temperature": 0, "max_tokens": 200,
            "lora": [{"id": 0, "scale": scale}], "chat_template_kwargs": {"enable_thinking": False}}
    r = urllib.request.Request("http://127.0.0.1:8099/v1/chat/completions", json.dumps(body).encode(), {"Content-Type": "application/json"})
    said = json.load(urllib.request.urlopen(r, timeout=300))
    return said["choices"][0]["message"]["content"].strip(), said["timings"]["predicted_per_second"]

_, check = sets()
exam = [q for q in json.load(open("/repo/agent/exam.json")) if not q.get("call")]
for scale in (0.0, 1.0):
    name = "с выученным" if scale else "без выученного"
    said = [ask(q, scale) for q, _ in check]
    exact = sum(s == a for (s, _), (_, a) in zip(said, check))
    form = sum(s.startswith("Сделано: ") and "\nОсталось: " in s and "\nДальше: " in s for s, _ in said)
    print(f"{name}: нужный вид {form} из {len(check)}, слово в слово {exact}, {sum(v for _, v in said) / len(said):.1f} токенов в секунду")
    print("  просьба:", check[0][0], "\n  ответ:", said[0][0].replace("\n", " | "))
    passed = []
    for q in exam:
        text = ask(q["ask"], scale)[0].lower()
        passed.append(any(w.lower() in text for w in q["want"]) and not any(w.lower() in text for w in q.get("never", [])))
        if not passed[-1]:
            print("  мимо:", q["ask"][:60], "->", text[:90].replace("\n", " "))
    print(f"  обычных вопросов верно {sum(passed)} из {len(exam)}")
