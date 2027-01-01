#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-2.0-or-later
"""Reune las licencias de las bibliotecas de Rust que van dentro del ejecutable."""
import json
import subprocess
from pathlib import Path

meta = json.loads(subprocess.check_output(["cargo", "metadata", "--format-version", "1", "--locked"]))
packages = {p["id"]: p for p in meta["packages"]}
nodes = {n["id"]: n for n in meta["resolve"]["nodes"]}
todo, seen = [meta["resolve"]["root"]], set()
while todo:
    i = todo.pop()
    if i not in seen:
        seen.add(i)
        todo += [d["pkg"] for d in nodes[i]["deps"] if any(k["kind"] is None for k in d["dep_kinds"])]
seen.discard(meta["resolve"]["root"])
print("qucs-mcp incluye estas bibliotecas de Rust:")
for p in sorted((packages[i] for i in seen), key=lambda p: p["name"]):
    print(f"\n{'=' * 72}\n{p['name']} {p['version']} ({p['license']})\n{p['repository'] or ''}\n")
    files = [f for f in Path(p["manifest_path"]).parent.iterdir()
             if f.is_file() and f.name.upper().startswith(("LICENSE", "COPYING", "NOTICE"))]
    # Con licencia doble se usa la MIT, que es compatible con la GPL-2.0
    chosen = [f for f in files if "MIT" in f.name.upper()] or files
    for f in sorted(chosen):
        print(f.read_text(encoding="utf-8", errors="replace").strip())
