# SPDX-License-Identifier: GPL-2.0-or-later
"""Plugin MCP para Qucs-S. Lo arranca Qucs-S; no necesita bibliotecas externas."""
import json
import os
import secrets
from pathlib import Path

import qucs
import server
import tools

DEFAULT_PORT = 47815

TEXTS = {
    "es": ("Funcionando. Para conectar Claude Code, ejecuta esto una sola vez en un terminal:\n\n{cmd}\n\n"
           "Los circuitos nuevos se guardan en:\n{work}",
           "El puerto {port} esta ocupado. Lo normal es que haya otra ventana de Qucs-S con el plugin activo: "
           "Claude esta conectado a esa."),
    "en": ("Running. To connect Claude Code, run this once in a terminal:\n\n{cmd}\n\n"
           "New circuits are saved in:\n{work}",
           "Port {port} is in use. Most likely another Qucs-S window has this plugin on: "
           "Claude is connected to that one."),
}


def settings(data: Path) -> dict:
    """Clave y puerto: se crean la primera vez y se mantienen para no tener que volver a conectar Claude."""
    f = data / "settings.json"
    try:
        s = json.loads(f.read_text(encoding="utf-8"))
    except (OSError, ValueError):
        s = {}
    if not isinstance(s.get("token"), str) or len(s["token"]) < 20:
        s["token"] = secrets.token_urlsafe(32)
    s.setdefault("port", DEFAULT_PORT)
    data.mkdir(parents=True, exist_ok=True)
    fd = os.open(f, os.O_WRONLY | os.O_CREAT | os.O_TRUNC, 0o600)
    with os.fdopen(fd, "w", encoding="utf-8") as h:
        json.dump(s, h, indent=2)
    return s


def main():
    def initialize(p):
        conf = settings(Path(p["dataDir"]))
        work = Path(conf.get("workdir") or Path(p["workspace"]) / "mcp").expanduser()
        tools.configure(qucs_bin=p["executable"], ngspice=p["ngspice"], version=p["version"], work=work)
        ok, busy = TEXTS["es" if p.get("language", "").startswith("es") else "en"]
        port = int(conf["port"])
        try:
            server.start(port, conf["token"], p["version"])
        except OSError:
            return {"status": busy.format(port=port)}
        cmd = (f"claude mcp add --transport http --scope user qucs-s http://127.0.0.1:{port}/mcp "
               f'--header "Authorization: Bearer {conf["token"]}"')
        return {"status": ok.format(cmd=cmd, work=work), "copy": cmd}

    qucs.run(initialize)


if __name__ == "__main__":
    main()
