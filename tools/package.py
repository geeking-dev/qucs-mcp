#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-2.0-or-later
"""Crea los paquetes instalables del plugin.

  package.py                                     paquete universal (usa el Python del usuario)
  package.py --python DIR --platform linux-x64   paquete con Python recortado incluido

DIR es un Python autonomo de python-build-standalone (por ejemplo, el de "uv python install").
"""
import argparse
import gzip
import io
import json
import re
import shutil
import tarfile
import tempfile
from pathlib import Path

SRC = Path(__file__).resolve().parent.parent / "src"

# Modulos que el plugin no usa, ni directa ni indirectamente
DROP = {"test", "idlelib", "tkinter", "turtledemo", "turtle.py", "ensurepip", "lib2to3", "site-packages", "venv",
        "pydoc_data", "pydoc.py", "distutils", "unittest", "doctest.py", "sqlite3", "curses", "dbm", "wsgiref",
        "xmlrpc", "multiprocessing", "concurrent", "asyncio", "ctypes", "_pyrepl", "mailbox.py", "pdb.py",
        "pickletools.py", "_pydecimal.py", "LICENSE.txt", "__phello__"}
DROP_EXT = re.compile(r"^(_test|_ctypes_test|xx|_tkinter|_sqlite3|_curses|_dbm|_gdbm|_lsprof|_dbg|sqlite3|tcl|tk|"
                      r"_zoneinfo_test|_asyncio|_multiprocessing|_ctypes|libffi|libcrypto|libssl|_ssl|_hashlib)", re.I)


def trim(python: Path, out: Path, platform: str) -> str:
    """Copia solo lo necesario de un Python y devuelve la ruta del interprete."""
    def lib(origin, target):
        def ignore(d, names):
            top = Path(d) == origin
            return [n for n in names if n == "__pycache__" or top and (n in DROP or n.startswith("config-"))
                    or n.endswith((".so", ".pyd", ".dll", ".a", ".lib")) and DROP_EXT.match(n)]
        shutil.copytree(origin, target, ignore=ignore)
    if platform.startswith("windows"):
        out.mkdir()
        for f in python.iterdir():
            if f.is_file() and not f.is_symlink() and (f.suffix == ".dll" or f.name in ("python.exe", "LICENSE.txt")):
                shutil.copy(f, out)
        (out / "DLLs").mkdir()
        for f in (python / "DLLs").iterdir():
            if f.suffix in (".pyd", ".dll") and not DROP_EXT.match(f.name):
                shutil.copy(f, out / "DLLs")
        lib(python / "Lib", out / "Lib")
        return "python.exe"
    std = next((python / "lib").glob("python3.*"))
    (out / "bin").mkdir(parents=True)
    exe = out / "bin" / "python3"
    shutil.copy(python / "bin" / std.name, exe)
    lib(std, out / "lib" / std.name)
    for f in python.rglob("LICENSE*"):
        shutil.copy(f, out)
        break
    return "bin/python3"


def pack(folder: Path, target: Path):
    """tar.gz sin enlaces ni datos del equipo que lo crea, para que sea reproducible."""
    raw = io.BytesIO()
    with tarfile.open(fileobj=raw, mode="w") as t:
        for f in sorted(folder.rglob("*")):
            i = t.gettarinfo(str(f), f"qucs-mcp/{f.relative_to(folder).as_posix()}")
            i.uid = i.gid = i.mtime = 0
            i.uname = i.gname = ""
            i.mode = 0o755 if f.is_dir() or f.name == "python3" or f.suffix == ".exe" else 0o644
            with open(f, "rb") if f.is_file() else io.BytesIO() as h:
                t.addfile(i, h if f.is_file() else None)
    with open(target, "wb") as h, gzip.GzipFile("", "wb", 9, h, 0) as z:
        z.write(raw.getvalue())


def main():
    a = argparse.ArgumentParser()
    a.add_argument("--python", type=Path)
    a.add_argument("--platform")
    a.add_argument("--out", type=Path, default=Path("dist"))
    o = a.parse_args()
    a.error("--python y --platform van juntos") if bool(o.python) != bool(o.platform) else None
    o.out.mkdir(exist_ok=True)
    with tempfile.TemporaryDirectory() as t:
        d = Path(t) / "p"
        shutil.copytree(SRC, d, ignore=shutil.ignore_patterns("__pycache__"))
        shutil.copy(SRC.parent / "LICENSE", d)
        m = json.loads((d / "plugin.json").read_text(encoding="utf-8"))
        kind = "universal"
        if o.python:
            kind = o.platform
            exe = trim(o.python.resolve(), d / "python", o.platform)
            m["runtime"]["bundled"] = {o.platform: "python/" + exe}
            (d / "plugin.json").write_text(json.dumps(m, indent=2, ensure_ascii=False), encoding="utf-8")
        target = o.out / f"qucs-mcp-{m['version']}-{kind}.tar.gz"
        pack(d, target)
        size = sum(f.stat().st_size for f in d.rglob("*") if f.is_file())
        print(f"{target}  {target.stat().st_size / 1e6:.2f} MB  (instalado: {size / 1e6:.2f} MB)")


if __name__ == "__main__":
    main()
