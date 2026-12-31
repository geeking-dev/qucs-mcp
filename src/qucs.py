# SPDX-License-Identifier: GPL-2.0-or-later
"""Comunicacion con Qucs-S: JSON-RPC, un mensaje por linea, por la entrada y la salida estandar."""
import itertools
import json
import os
import queue
import sys
import threading
import traceback

_out = sys.stdout.buffer
sys.stdout = sys.stderr                 # un print olvidado no debe romper el protocolo
_write = threading.Lock()
_ids = itertools.count(1)
_waiting = {}


class QucsError(Exception):
    """Qucs-S ha rechazado la peticion."""


def _send(message):
    data = json.dumps({"jsonrpc": "2.0", **message}, ensure_ascii=False).encode() + b"\n"
    with _write:
        _out.write(data)
        _out.flush()


def call(method, timeout=60, **params):
    """Pide algo a Qucs-S y espera la respuesta. Se puede llamar desde cualquier hilo."""
    i, q = next(_ids), queue.Queue(1)
    _waiting[i] = q
    try:
        _send({"id": i, "method": method, "params": params})
        r = q.get(timeout=timeout)
    except queue.Empty:
        raise QucsError("Qucs-S no responde. Quiza tenga un dialogo abierto esperando al usuario.") from None
    finally:
        _waiting.pop(i, None)
    if "error" in r:
        raise QucsError(r["error"]["message"])
    return r["result"]


def run(initialize):
    """Atiende a Qucs-S hasta que pida terminar o se cierre."""
    for line in sys.stdin.buffer:
        try:
            m = json.loads(line)
        except ValueError:
            continue
        if "method" not in m:
            q = _waiting.get(m.get("id"))
            if q:
                q.put(m)
        elif m["method"] == "initialize":
            try:
                _send({"id": m["id"], "result": initialize(m["params"])})
            except Exception as e:
                traceback.print_exc()
                _send({"id": m["id"], "error": {"code": -32000, "message": f"{type(e).__name__}: {e}"}})
        elif m["method"] == "shutdown":
            break
    sys.stderr.flush()
    os._exit(0)                         # hay hilos del servidor que pueden seguir ocupados
