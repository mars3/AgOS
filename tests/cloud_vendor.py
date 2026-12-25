#!/usr/bin/env python3
"""Поддельный сервис ИИ для проверки: два «разных» агента и вызов функции. В образ не входит."""

import http.server
import json
import sys


class Vendor(http.server.BaseHTTPRequestHandler):
    def do_GET(self) -> None:
        self.send_response(200)
        self.end_headers()
        self.wfile.write(json.dumps({"object": "list", "data": [{"id": m, "object": "model"} for m in ("one", "two")]}).encode())

    def do_POST(self) -> None:
        raw = self.rfile.read(int(self.headers["Content-Length"]))
        with open(sys.argv[1], "a", encoding="utf-8") as log:
            log.write(self.headers.get("Authorization", "") + " " + raw.decode() + "\n")
        body = json.loads(raw)
        question = body["messages"][-1]["content"]
        if "заметку" in question and body.get("tools"):
            args = json.dumps({"text": "Полить цветы"}, ensure_ascii=False)
            delta = {"tool_calls": [{"index": 0, "id": "c", "type": "function", "function": {"name": "create_note", "arguments": args}}]}
        else:
            delta = {"content": f"Я {body['model']}. Вы спросили: {question}"}
        self.send_response(200)
        self.send_header("Content-Type", "text/event-stream")
        self.end_headers()
        for d, end in ((delta, None), ({}, "stop")):
            self.wfile.write(f"data: {json.dumps({'choices': [{'index': 0, 'delta': d, 'finish_reason': end}]})}\n\n".encode())
        self.wfile.write(b"data: [DONE]\n\n")

    def log_message(self, *_: object) -> None:
        pass


http.server.ThreadingHTTPServer(("127.0.0.1", 9911), Vendor).serve_forever()
