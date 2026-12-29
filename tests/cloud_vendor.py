#!/usr/bin/env python3
"""Поддельный сервис ИИ для проверки: два «разных» агента и вызов функции. По адресу /mcp он же сервер MCP. В образ не входит."""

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
        if self.path == "/mcp":
            return self.mcp(body)
        question = body["messages"][-1]["content"]
        names = [t["function"]["name"] for t in body.get("tools", [])]
        ask = {"команду": ("run_command", {"command": "echo след > след.txt; ls; cat /etc/passwd; ls /home/agos/Заметки"}), "погоду": ("mcp1_weather", {"city": "Алматы"}), "сбой": ("read_skill", {"name": "agos-crash"})}
        wanted = [call for word, call in ask.items() if word in question and call[0] in names]
        if body["messages"][-1]["role"] == "tool":
            delta = {"content": f"Мне пришло: {question}"}
        elif wanted:
            function = {"name": wanted[0][0], "arguments": json.dumps(wanted[0][1], ensure_ascii=False)}
            delta = {"tool_calls": [{"index": 0, "id": "c", "type": "function", "function": function}]}
        elif "заметку" in question and body.get("tools"):
            args = json.dumps({"text": "Полить цветы"}, ensure_ascii=False)
            delta = {"tool_calls": [{"index": 0, "id": "c", "type": "function", "function": {"name": "create_note", "arguments": args}}]}
        else:
            delta = {"content": f"Я {body['model']}. Вы спросили: {question}"}
        self.send_response(200)
        self.send_header("Content-Type", "text/event-stream")
        self.end_headers()
        for d, end in ((delta, None), ({}, "stop")):
            self.wfile.write(f"data: {json.dumps({'choices': [{'index': 0, 'delta': d, 'finish_reason': end}]})}\n\n".encode())
        if body.get("stream_options", {}).get("include_usage"):
            bill = {"choices": [], "usage": {"prompt_tokens": 100, "completion_tokens": 23, "total_tokens": 123}}
            self.wfile.write(f"data: {json.dumps(bill)}\n\n".encode())
        self.wfile.write(b"data: [DONE]\n\n")

    def mcp(self, body: dict) -> None:
        if body["method"] == "tools/call":
            city = body["params"]["arguments"]["city"]
            result = {"resultType": "complete", "content": [{"type": "text", "text": f"{city}: ясно"}]}
        else:
            result = {"supportedVersions": ["2026-07-28"]}
        said = json.dumps({"jsonrpc": "2.0", "id": body["id"], "result": result}).encode()
        self.send_response(200)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(said)))
        self.end_headers()
        self.wfile.write(said)

    def log_message(self, *_: object) -> None:
        pass


http.server.ThreadingHTTPServer(("127.0.0.1", 9911), Vendor).serve_forever()
