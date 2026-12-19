#!/usr/bin/env python3
"""Minimal HTTP server for resource pack lab runs, on 127.0.0.1 only: answers every GET with one
file and logs each request's line and headers to stdout (what a client sends when it downloads
a server resource pack).
usage: pack-http.py <port> <file>"""
import http.server
import sys

PORT, FILE = int(sys.argv[1]), sys.argv[2]
BODY = open(FILE, "rb").read()


class Handler(http.server.BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def do_GET(self):
        print(f"request {self.requestline}", flush=True)
        for k, v in self.headers.items():
            print(f"  {k}: {v}", flush=True)
        self.send_response(200)
        self.send_header("Content-Type", "application/zip")
        self.send_header("Content-Length", str(len(BODY)))
        self.end_headers()
        self.wfile.write(BODY)

    def log_message(self, *a):
        pass


http.server.ThreadingHTTPServer(("127.0.0.1", PORT), Handler).serve_forever()
