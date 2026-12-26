#!/usr/bin/python3 -I
"""Подставные llama-server и программа обучения для tests/learn_inside.sh: ведут себя как настоящие, но ничего не считают.

Как прошло «обучение», решает файл /tmp/learn-mode: good, forgetful (разучилась), same (не стало лучше), slow, crash.
Чему равна надстройка, записано в ней самой."""
import json, os, socketserver, sys, time
from http.server import BaseHTTPRequestHandler

args = sys.argv[1:]
def arg(*names):
    return [args[i + 1] for i, a in enumerate(args[:-1]) if a in names]
def mode():
    return open("/tmp/learn-mode").read().strip()

def trainer():
    rows = [json.loads(l)["messages"][0]["content"] for l in open(arg("--file")[0])]
    assert all(r.startswith("PROMPT") and r.endswith("<|im_end|>\n") for r in rows), rows[0]
    assert open(arg("--chat-template-file")[0]).read().startswith("{%")
    assert int(arg("--ctx-size")[0]) == 1024
    train = int(len(rows) * (1.0 - float(arg("--val-split")[0])))
    lora = arg("--lora")
    say = lambda what, n, of, loss, end=" \r": print(f"{what}[#] data={n:07}/{of:07} loss={loss:.5f}±0.1 acc=1%", end=end, file=sys.stderr, flush=True)
    if float(arg("--learning-rate")[0]) == 0:
        assert train == 1, train
        kind = open(lora[0]).read() if lora else "base"
        say("train: ", 1, 1, 9.0, "\n")
        say("val:   ", len(rows) - 1, len(rows) - 1, {"base": 2.0, "same": 2.0}.get(kind, 1.5), "\n")
        return
    held = [r for r in rows[train:]]
    assert held and not set(held) & set(rows[:train]), "проверочный пример попал в обучение"
    open("/tmp/learn-rows", "w").write("".join(rows))
    if mode() == "crash":
        sys.exit("нет памяти")
    os.makedirs(arg("--checkpoint-save-dir")[0] + "/checkpoint_step_00000020", exist_ok=True)
    for n in range(1, 6 if mode() != "slow" else 600):
        say("train: ", n, 600, 2.0)
        time.sleep(1)
    open(arg("--output")[0], "w").write(mode())

class Server(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"
    loras = [open(p).read() for p in arg("--lora")]
    def log_message(self, *a): pass
    def handle(self):
        try: super().handle()
        except BrokenPipeError: pass
    def address_string(self): return "unix"
    def send(self, body, kind="application/json"):
        self.send_response(200); self.send_header("Content-Length", str(len(body))); self.send_header("Content-Type", kind); self.end_headers(); self.wfile.write(body)
    def do_GET(self): self.send(b"{}")
    def do_POST(self):
        body = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
        if self.path == "/apply-template":
            assert body["messages"][0]["role"] == "system" and body["messages"][-1]["role"] != "assistant"
            return self.send(json.dumps({"prompt": "PROMPT " + body["messages"][-1]["content"]}).encode())
        if self.path == "/tokenize":
            return self.send(json.dumps({"tokens": [1] * (len(body["content"]) // 3)}).encode())
        on = [self.loras[l["id"]] for l in body.get("lora", []) if l["scale"]]
        q = next(q for q in json.load(open(EXAM)) if q["ask"] == body["messages"][-1]["content"])
        delta = {"content": "не знаю"}
        if not (on == ["forgetful"] and q["ask"].startswith("Какая столица")):
            text = " ".join(q.get("want", ["да"]))
            named = [t["function"]["name"] for t in body.get("tools", [])]
            delta = {"content": text}
            if q.get("call") in named:
                delta = {"tool_calls": [{"index": 0, "id": "1", "function": {"name": q["call"], "arguments": json.dumps({"a": text}, ensure_ascii=False)}}]}
        self.send(f"data: {json.dumps({'choices': [{'delta': delta}]})}\n\ndata: [DONE]\n\n".encode(), "text/event-stream")

EXAM = "/tmp/exam.json"
if "agos-finetune" in sys.argv[0]:
    trainer()
else:
    if "broken" in Server.loras:
        sys.exit("не та надстройка")
    path = arg("--host")[0]
    class Unix(socketserver.ThreadingMixIn, socketserver.UnixStreamServer):
        def get_request(self):
            s, _ = super().get_request(); return s, ("unix", 0)
    Unix(path, Server).serve_forever()
