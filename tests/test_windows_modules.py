# SPDX-License-Identifier: GPL-2.0-or-later
"""Simula un Python sin los modulos compilados que quita tools/package.py."""
import sys
import tempfile
from pathlib import Path

for m in ("_ssl", "ssl", "_hashlib", "_ctypes", "ctypes", "_asyncio", "asyncio", "_multiprocessing", "multiprocessing",
          "_sqlite3", "sqlite3", "tkinter", "unittest", "doctest", "concurrent", "pydoc", "_pydecimal", "xmlrpc", "venv"):
    sys.modules[m] = None
sys.path.insert(0, str(Path(__file__).resolve().parent.parent / "src"))
import main, qucs, results, server, tools  # noqa: E401, E402, F401

with tempfile.TemporaryDirectory() as t:
    conf = main.settings(Path(t))
    assert main.settings(Path(t)) == conf
s = server.start(0, conf["token"], "x")
import urllib.request  # noqa: E402
port = s.server_address[1]
r = urllib.request.Request(f"http://127.0.0.1:{port}/mcp", b'{"jsonrpc":"2.0","id":1,"method":"tools/list"}',
                           {"Authorization": "Bearer " + conf["token"]})
assert b"live_edit" in urllib.request.build_opener(urllib.request.ProxyHandler({})).open(r).read()
sys.stderr.write("ok\n")
