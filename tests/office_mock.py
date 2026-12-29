#!/usr/bin/env python3
"""Вместо agos-agent: отвечает на том же сокете заранее известным. office_mock.py <сокет> <журнал запросов>"""

import json
import os
import socket
import sys
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

MODELS = [{"id": "own", "display_name": "Своя модель, без интернета", "supports_images": False}, {"id": "test/cloud", "display_name": "Чужой ИИ"}]


class Handler(BaseHTTPRequestHandler):
    def address_string(self) -> str:
        return "сокет"

    def log_message(self, *_: object) -> None:
        pass

    def start(self, kind: str) -> None:
        self.send_response(200)
        self.send_header("Content-Type", kind)
        self.end_headers()

    def do_GET(self) -> None:
        self.start("application/json")
        self.wfile.write(json.dumps({"object": "list", "data": MODELS}).encode())

    def do_POST(self) -> None:
        asked = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
        with open(sys.argv[2], "a", encoding="utf-8") as f:
            f.write(json.dumps(asked, ensure_ascii=False) + "\n")
        if "response_format" in asked:
            text = '{"text": "Продажи выросли на 12%."}'
        else:
            text = f"Ответ от {asked['model']}."
        self.start("text/event-stream")
        for choice in ({"delta": {"content": text}}, {"delta": {}, "finish_reason": "stop"}):
            self.wfile.write(f"data: {json.dumps({'choices': [{'index': 0, **choice}]})}\n\n".encode())
        self.wfile.write(b"data: [DONE]\n\n")


class Server(ThreadingHTTPServer):
    address_family = socket.AF_UNIX

    def server_bind(self) -> None:
        self.socket.bind(self.server_address)


if __name__ == "__main__":
    server = Server(sys.argv[1], Handler)
    os.chmod(sys.argv[1], 0o666)
    server.serve_forever()
