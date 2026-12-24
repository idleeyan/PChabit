# -*- coding: utf-8 -*-
"""Local trainer hub service for the game portal.

Serves the portal folder and exposes:
  GET  /api/ping           -> service status
  GET  /api/list           -> trainer list
  POST /api/launch?id=ID   -> launch a whitelisted trainer
  POST /api/open?id=ID&k=N -> open a whitelisted folder/file target
"""
import json
import os
import threading
import webbrowser
from functools import partial
from http.server import SimpleHTTPRequestHandler, ThreadingHTTPServer
from urllib.parse import urlparse, parse_qs, quote

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(HERE)            # portal folder (served as web root)
WORKSPACE = os.path.dirname(ROOT)       # E:\game-related workspace
PORT = 9600


def load_trainers():
    with open(os.path.join(HERE, "trainers.js"), encoding="utf-8") as f:
        raw = f.read()
    start = raw.index("/*DATA*/") + len("/*DATA*/")
    end = raw.index("/*END*/")
    return json.loads(raw[start:end])


TRAINERS = load_trainers()
BY_ID = {t["id"]: t for t in TRAINERS}


def resolve(rel):
    path = os.path.normpath(os.path.join(WORKSPACE, rel.replace("/", os.sep)))
    if not path.startswith(os.path.normpath(WORKSPACE)):
        raise ValueError("path outside workspace")
    return path


class Handler(SimpleHTTPRequestHandler):
    def _json(self, code, obj):
        body = json.dumps(obj, ensure_ascii=False).encode("utf-8")
        self.send_response(code)
        self.send_header("Content-Type", "application/json; charset=utf-8")
        self.send_header("Cache-Control", "no-store")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def log_message(self, fmt, *args):
        pass

    def do_GET(self):
        url = urlparse(self.path)
        if url.path == "/":
            self.send_response(302)
            self.send_header("Location", "/" + quote("修改器中心/index.html"))
            self.end_headers()
            return
        if url.path == "/api/ping":
            self._json(200, {"ok": True, "count": len(TRAINERS), "port": PORT})
            return
        if url.path == "/api/list":
            self._json(200, {"ok": True, "trainers": TRAINERS})
            return
        super().do_GET()

    def do_POST(self):
        url = urlparse(self.path)
        query = parse_qs(url.query)
        if url.path == "/api/launch":
            tid = (query.get("id") or [""])[0]
            trainer = BY_ID.get(tid)
            if not trainer or not trainer.get("launch"):
                self._json(400, {"ok": False, "error": "no launcher"})
                return
            path = resolve(trainer["launch"]["path"])
            if not os.path.exists(path):
                self._json(404, {"ok": False, "error": "file not found", "path": path})
                return
            try:
                os.startfile(path)
            except OSError as exc:
                self._json(500, {"ok": False, "error": str(exc)})
                return
            self._json(200, {"ok": True, "path": path})
            return
        if url.path == "/api/open":
            tid = (query.get("id") or [""])[0]
            trainer = BY_ID.get(tid)
            targets = (trainer or {}).get("opens") or []
            try:
                index = int((query.get("k") or ["0"])[0])
            except ValueError:
                index = -1
            if not trainer or index < 0 or index >= len(targets):
                self._json(400, {"ok": False, "error": "bad target"})
                return
            path = resolve(targets[index]["path"])
            if not os.path.exists(path):
                self._json(404, {"ok": False, "error": "file not found", "path": path})
                return
            try:
                os.startfile(path)
            except OSError as exc:
                self._json(500, {"ok": False, "error": str(exc)})
                return
            self._json(200, {"ok": True, "path": path})
            return
        self._json(404, {"ok": False, "error": "not found"})


def main():
    handler = partial(Handler, directory=ROOT)
    try:
        httpd = ThreadingHTTPServer(("127.0.0.1", PORT), handler)
    except OSError as exc:
        print("Port %d is unavailable: %s" % (PORT, exc))
        print("Close the program using this port and retry.")
        input("Press Enter to exit...")
        return
    url = "http://127.0.0.1:%d/" % PORT
    print("Trainer hub running at %s" % url)
    print("Close this window to stop the service.")
    threading.Timer(1.0, lambda: webbrowser.open(url)).start()
    httpd.serve_forever()


if __name__ == "__main__":
    main()
