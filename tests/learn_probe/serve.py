"""Разговор с настоящим llama-server: сложить набор для learn.py или проверить слой так, как это делает agos-learn."""
import json, sys, urllib.request

rows = [json.loads(l) for l in open("/work/bodies.jsonl")]
of = lambda kind: [r for r in rows if r["kind"] == kind]

def post(path, body):
    r = urllib.request.Request("http://127.0.0.1:8099" + path, json.dumps(body).encode(), {"Content-Type": "application/json"})
    return json.load(urllib.request.urlopen(r, timeout=600))

def fold():
    with open("/work/pairs.jsonl", "w") as f:
        print(json.dumps({"pack": 1, "pairs": len(of("teach"))}), file=f)
        for r in of("teach") + of("usual"):
            row = {"prompt": post("/apply-template", r["body"])["prompt"]}
            print(json.dumps(row | ({"answer": r["answer"]} if "answer" in r else {}), ensure_ascii=False), file=f)

def ask(r, scale):
    said = post("/v1/chat/completions", r["body"] | {"temperature": 0, "max_tokens": 300, "lora": [{"id": 0, "scale": scale}]})
    m = said["choices"][0]["message"]
    return (m.get("content") or "").strip(), [c["function"] for c in m.get("tool_calls") or []]

def passed(r, text, calls):
    named = calls[0]["name"] == r["call"] if r["call"] and calls else not r["call"] and not calls and bool(text)
    said = (text + " " + "".join(c["arguments"] for c in calls)).lower()
    has = lambda ws: any(w.lower() in said for w in ws)
    return named and (not r["want"] or has(r["want"])) and not has(r["never"])

def judge():
    was = None
    for scale in (0.0, 1.0, 0.7):
        said = [ask(r, scale)[0] for r in of("check")]
        exact = sum(s == r["answer"] for s, r in zip(said, of("check")))
        print(f"{f'со слоем в силу {scale}' if scale else 'без слоя'}: слово в слово {exact} из {len(said)}. Например: {said[0][:110]!r}")
        now = []
        for r in of("exam"):
            text, calls = ask(r, scale)
            now.append(passed(r, text, calls))
            if not now[-1]:
                print("  мимо:", r["body"]["messages"][-1]["content"][:50], "->", text[:90].replace("\n", " "), [c["name"] for c in calls])
        print(f"  экзамен {sum(now)} из {len(now)}", "" if was is None else f", разучилась на {sum(a and not b for a, b in zip(was, now))}")
        was = was or now

{"fold": fold, "judge": judge}[sys.argv[1]]()
