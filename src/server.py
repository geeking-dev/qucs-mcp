# SPDX-License-Identifier: GPL-2.0-or-later
"""Servidor MCP por HTTP, solo para este equipo.

Entiende la revision 2026-07-28 (sin sesion) y las anteriores, que empiezan con initialize.
"""
import base64
import hmac
import json
import sys
import threading
import traceback
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

import tools

MODERN = ["2026-07-28"]
LEGACY = ["2025-11-25", "2025-06-18", "2025-03-26"]
META = "io.modelcontextprotocol/"
MAX_BODY = 8 * 1024 * 1024
_one = threading.Lock()                 # las herramientas comparten archivos: de una en una
_info = {"name": "qucs-s", "version": "0.1.0"}


class RpcError(Exception):
    def __init__(self, code, message, http=200, data=None):
        super().__init__(message)
        self.http = http
        self.body = {"code": code, "message": message, **({"data": data} if data else {})}


def _call_tool(params):
    name, args = params.get("name"), params.get("arguments") or {}
    if name not in tools.TOOLS:
        raise RpcError(-32602, f"Unknown tool: {name}")
    try:
        with _one:
            r = tools.TOOLS[name].run(args)
        if isinstance(r, bytes):
            content = {"type": "image", "data": base64.b64encode(r).decode(), "mimeType": "image/png"}
        else:
            content = {"type": "text", "text": r}
        return {"content": [content], "isError": False}
    except Exception as e:
        if not isinstance(e, (ValueError, RuntimeError)) and type(e).__name__ != "QucsError":
            traceback.print_exc()
        return {"content": [{"type": "text", "text": f"{type(e).__name__}: {e}"}], "isError": True}


def _dispatch(m, headers):
    """Devuelve el resultado de una peticion JSON-RPC."""
    method, params = m["method"], m.get("params") or {}
    version = (params.get("_meta") or {}).get(META + "protocolVersion")
    if version is None and headers.get("MCP-Protocol-Version") in MODERN:
        raise RpcError(-32020, "Header mismatch: _meta has no protocol version", 400)
    modern = version is not None
    if modern:
        if version not in MODERN:
            raise RpcError(-32022, "Unsupported protocol version", 400, {"supported": MODERN + LEGACY, "requested": version})
        if headers.get("MCP-Protocol-Version") != version or headers.get("Mcp-Method") != method:
            raise RpcError(-32020, "Header mismatch: MCP-Protocol-Version or Mcp-Method", 400)
        if method == "tools/call":
            h = headers.get("Mcp-Name") or ""
            if h.startswith("=?base64?") and h.endswith("?="):
                h = base64.b64decode(h[9:-2]).decode(errors="replace")
            if h != params.get("name"):
                raise RpcError(-32020, "Header mismatch: Mcp-Name", 400)

    if method == "tools/list":
        r = {"tools": [t.schema() for t in tools.TOOLS.values()]}
        cache = True
    elif method == "tools/call":
        r, cache = _call_tool(params), False
    elif method == "server/discover" and modern:
        r = {"supportedVersions": MODERN + LEGACY, "capabilities": {"tools": {}}, "instructions": tools.INSTRUCTIONS}
        cache = True
    elif method == "initialize" and not modern:
        asked = params.get("protocolVersion")
        return {"protocolVersion": asked if asked in LEGACY else LEGACY[0], "capabilities": {"tools": {}},
                "serverInfo": _info, "instructions": tools.INSTRUCTIONS}
    elif method == "ping" and not modern:
        return {}
    else:
        raise RpcError(-32601, "Method not found", 404 if modern else 200)
    if modern:
        r = {**r, "resultType": "complete", "_meta": {META + "serverInfo": _info}}
        if cache:
            r.update(ttlMs=0, cacheScope="private")
    return r


class Handler(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"
    server_version = "qucs-mcp"
    sys_version = ""
    timeout = 120

    def _reply(self, code, body=None, **headers):
        data = b"" if body is None else json.dumps(body, ensure_ascii=False).encode()
        self.send_response(code)
        for k, v in headers.items():
            self.send_header(k.replace("_", "-"), v)
        if data:
            self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)

    def _allowed(self):
        """Una pagina web abierta en el navegador no debe poder usar este servidor."""
        port = self.server.server_address[1]
        hosts = {f"127.0.0.1:{port}", f"localhost:{port}"}
        origin = self.headers.get("Origin")
        code = None
        if self.headers.get("Host") not in hosts or origin is not None and origin not in {"http://" + h for h in hosts}:
            code = 403
        elif not hmac.compare_digest((self.headers.get("Authorization") or "").encode(), b"Bearer " + self.server.token):
            code = 401
        elif self.path != "/mcp":
            code = 404
        if code:
            self.close_connection = True
            self._reply(code, Connection="close")
        return code is None

    def do_POST(self):
        if not self._allowed():
            return
        try:
            size = int(self.headers.get("Content-Length", ""))
        except ValueError:
            size = -1
        if not 0 <= size <= MAX_BODY:
            self.close_connection = True
            return self._reply(413 if size > MAX_BODY else 411, Connection="close")
        i = None
        try:
            try:
                m = json.loads(self.rfile.read(size))
            except ValueError:
                raise RpcError(-32700, "Parse error", 400) from None
            if not isinstance(m, dict) or not isinstance(m.get("params", {}), dict):
                raise RpcError(-32600, "Invalid request", 400)
            if "id" not in m or "method" not in m:      # notificacion
                return self._reply(202)
            i = m["id"]
            self._reply(200, {"jsonrpc": "2.0", "id": i, "result": _dispatch(m, self.headers)})
        except RpcError as e:
            self._reply(e.http, {"jsonrpc": "2.0", "id": i, "error": e.body})

    def do_GET(self):
        if self._allowed():
            self._reply(405, Allow="POST")

    do_DELETE = do_GET

    def log_message(self, fmt, *args):
        if not str(args[1] if len(args) > 1 else "").startswith("2"):
            sys.stderr.write(fmt % args + "\n")


class _Server(ThreadingHTTPServer):
    daemon_threads = True
    # En Windows esa opcion dejaria que dos programas usaran el mismo puerto
    allow_reuse_address = sys.platform != "win32"

    def handle_error(self, request, client_address):
        if not isinstance(sys.exc_info()[1], (ConnectionError, TimeoutError)):
            super().handle_error(request, client_address)


def start(port, token, version):
    s = _Server(("127.0.0.1", port), Handler)
    s.token = token.encode()
    threading.Thread(target=s.serve_forever, daemon=True).start()
    return s
