#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-2.0-or-later
"""Arranca el plugin haciendo de Qucs-S y comprueba lo basico: smoke.py EJECUTABLE"""
import http.client
import json
import os
import socket
import subprocess
import sys
import tempfile
import threading
from pathlib import Path

LINE = '<R R1 1 200 100 -26 15 0 0 "1 kOhm" 1 "26.85" 0 "0.0" 0 "0.0" 0 "26.85" 0 "european" 0>'
NAMES = ["R", "Temp", "Tc1", "Tc2", "Tnom", "Symbol"]
DOC = {
    "path": "", "changed": True, "schematic": True, "revision": "abc", "diagrams": [],
    "content": f'* \n{LINE}\n</>\n<100 100 170 100 "in" 110 70 20 "">\n</>\n</>\n</>\n',
    "components": [{
        "name": "R1", "model": "R", "active": True, "selected": True, "box": [170, 89, 230, 111], "text": [174, 115],
        "ports": [[170, 100], [230, 100]], "line": LINE,
        "props": [[n, v, n == "R"] for n, v in zip(NAMES, LINE.split('"')[1::2])]}]}

with socket.socket() as s:
    s.bind(("127.0.0.1", 0))
    port = s.getsockname()[1]
with tempfile.TemporaryDirectory() as tmp:
    data, work = Path(tmp, "data"), Path(tmp, "espacio de trabajo")
    data.mkdir()
    (data / "settings.json").write_text(json.dumps({"port": port}))
    p = subprocess.Popen([sys.argv[1]], stdin=subprocess.PIPE, stdout=subprocess.PIPE)

    def send(**m):
        p.stdin.write(json.dumps({"jsonrpc": "2.0", **m}).encode() + b"\n")
        p.stdin.flush()

    send(id=1, method="initialize", params={
        "api": 1, "version": "26.2.0", "executable": str(Path(tmp, "no-existe")), "ngspice": "ngspice",
        "workspace": str(work), "dataDir": str(data), "language": "es_ES", "permissions": []})
    hello = json.loads(p.stdout.readline())["result"]
    assert hello["copy"].startswith("claude mcp add"), hello
    token = json.loads((data / "settings.json").read_text())["token"]
    applied = []

    def qucs():
        for line in p.stdout:
            m = json.loads(line)
            if m["method"] == "schematic.apply":
                applied.append(m["params"]["content"])
            send(id=m["id"], result=DOC)
    threading.Thread(target=qucs, daemon=True).start()

    def post(method, params=None, key=token, **headers):
        c = http.client.HTTPConnection("127.0.0.1", port, timeout=30)
        body = json.dumps({"jsonrpc": "2.0", "id": 7, "method": method, "params": params or {}})
        c.request("POST", "/mcp", body, {"Authorization": "Bearer " + key, **headers})
        r = c.getresponse()
        text = r.read()
        return r.status, json.loads(text) if text else None

    def tool(name, **args):
        r = post("tools/call", {"name": name, "arguments": args})[1]["result"]
        return r["isError"], r["content"][0]["text"]

    assert post("ping", key="mala")[0] == 401
    assert post("ping", Origin="https://example.com")[0] == 403
    assert post("initialize", {"protocolVersion": "2025-06-18"})[1]["result"]["protocolVersion"] == "2025-06-18"
    assert len(post("tools/list")[1]["result"]["tools"]) == 11
    bad, text = tool("live_read")
    assert not bad and "* R1 [R] centro (200,100)" in text and "1=in" in text, text
    bad, text = tool("live_edit", set_props={"R1": {"R": "4.7k"}})
    assert not bad and '"4.7k" 1 "26.85"' in applied[-1], text
    for args in ({"remove": ["R1"]}, {"clear": True}):
        bad, text = tool("live_edit", **args)
        assert not bad and applied[-1] == "* \n" + "</>\n" * 4, (text, applied[-1])
    assert tool("live_edit", clear=True, remove=["R1"])[0] and tool("live_edit", remove=["grafica:1"])[0]
    bad, text = tool("create_circuit", file="otro.sch", components=[])
    assert bad and "PREGUNTA AL USUARIO" in text and not (work / "mcp" / "otro.sch").exists(), text
    for where in ("new", "replace", "beside"):
        bad, text = tool("create_circuit", file="otro.sch", components=[], where=where, user_said="como antes")
        assert bad and "PREGUNTA AL USUARIO" in text, text
        again = {"components": [], "where": "replace", "user_said": "sustituir", "code": text.split('code="')[1].split('"')[0]}
        assert "No hay componentes" in tool("create_circuit", **again)[1]
        assert "PREGUNTA AL USUARIO" in tool("create_circuit", **again)[1]
    bad, text = tool("live_copy", file="copia.sch")
    copy = work / "mcp" / "copia.sch"
    assert not bad and copy.is_file() and "\\\\?\\" not in text, text
    assert "<R R1" in tool("read_schematic", file="copia.sch")[1]
    for name in ("../fuera.sch", str(Path(tmp, "fuera.sch")), "copia.txt"):
        assert tool("read_schematic", file=name)[0], name
    bad, text = tool("get_netlist", file="copia.sch")
    assert bad and "No encuentro" in text, text
    if os.name == "posix":
        assert (data / "settings.json").stat().st_mode & 0o77 == 0
    p.stdin.close()
    assert p.wait(5) == 0
print("correcto")
