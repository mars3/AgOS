#!/usr/bin/python3 -I
"""Подставной llama-server для tests/learn_inside.sh: ведёт себя как настоящий, но ничего не считает.

Каков слой, записано в нём самом после подписи: good, best (ещё лучше), forgetful (разучилась), same (не стало лучше), slow, broken."""
import json, os, socketserver, sys, time
from http.server import BaseHTTPRequestHandler

args = sys.argv[1:]
def arg(*names):
    return [args[i + 1] for i, a in enumerate(args[:-1]) if a in names]

class Server(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"
    loras = [open(p).read().split()[-1] for p in arg("--lora")]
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
        on = [self.loras[l["id"]] for l in body.get("lora", []) if l["scale"]]
        if on == ["slow"]:
            time.sleep(1)
        said = body["messages"][-1]["content"]
        q = next((q for q in json.load(open(EXAM)) if q["ask"] == said), None)
        delta = {"content": "не знаю"}
        if q is None:
            # Проверочная просьба: выучившая модель отвечает так, как принял человек.
            delta = {"content": said.replace("вопрос", "ответ") + ("" if on == ["best"] else " вот так") if on and on != ["same"] else "не знаю"}
        elif not (on == ["forgetful"] and q["ask"].startswith("Какая столица")):
            text = " ".join(q.get("want", ["да"]))
            named = [t["function"]["name"] for t in body.get("tools", [])]
            delta = {"content": text}
            if q.get("call") in named:
                delta = {"tool_calls": [{"index": 0, "id": "1", "function": {"name": q["call"], "arguments": json.dumps({"a": text}, ensure_ascii=False)}}]}
        self.send(f"data: {json.dumps({'choices': [{'delta': delta}]})}\n\ndata: [DONE]\n\n".encode(), "text/event-stream")

EXAM = "/tmp/exam.json"
if "broken" in Server.loras:
    sys.exit("не тот слой")
path = arg("--host")[0]
class Unix(socketserver.ThreadingMixIn, socketserver.UnixStreamServer):
    def get_request(self):
        s, _ = super().get_request(); return s, ("unix", 0)
Unix(path, Server).serve_forever()
