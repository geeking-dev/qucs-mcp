// SPDX-License-Identifier: GPL-2.0-or-later
//! Servidor MCP por HTTP, solo para este equipo.
//!
//! Entiende la revision 2026-07-28 (sin sesion) y las anteriores, que empiezan con initialize.
use crate::{base64, qucs::lock, tools};
use serde_json::{json, Map, Value};
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

const MODERN: &[&str] = &["2026-07-28"];
const LEGACY: &[&str] = &["2025-11-25", "2025-06-18", "2025-03-26"];
const MAX_BODY: usize = 8 * 1024 * 1024;
const MAX_HEAD: u64 = 64 * 1024;
const MAX_CONNECTIONS: usize = 64;

/// Las herramientas comparten archivos: de una en una
static ONE: Mutex<()> = Mutex::new(());
static CONNECTIONS: AtomicUsize = AtomicUsize::new(0);

struct RpcError {
    http: u16,
    body: Value,
}

fn error(code: i32, message: impl Into<String>, http: u16) -> RpcError {
    RpcError { http, body: json!({"code": code, "message": message.into()}) }
}

struct Request {
    method: String,
    path: String,
    headers: Vec<(String, String)>,
}

impl Request {
    /// Valor de una cabecera; si esta repetida no se acepta ninguna
    fn header(&self, name: &str) -> Option<&str> {
        let mut found = self.headers.iter().filter(|h| h.0.eq_ignore_ascii_case(name));
        match (found.next(), found.next()) {
            (Some(h), None) => Some(&h.1),
            _ => None,
        }
    }

    fn has(&self, name: &str) -> bool {
        self.headers.iter().any(|h| h.0.eq_ignore_ascii_case(name))
    }
}

fn info() -> Value {
    json!({"name": "qucs-s", "version": env!("CARGO_PKG_VERSION")})
}

fn versions() -> Vec<&'static str> {
    [MODERN, LEGACY].concat()
}

fn call_tool(params: &Map<String, Value>) -> Result<Value, RpcError> {
    let name = params.get("name").and_then(Value::as_str).unwrap_or_default();
    if !tools::exists(name) {
        return Err(error(-32602, format!("Unknown tool: {name}"), 200));
    }
    let empty = Map::new();
    let args = match params.get("arguments") {
        None | Some(Value::Null) => &empty,
        Some(Value::Object(a)) => a,
        Some(_) => return Err(error(-32602, "arguments must be an object", 200)),
    };
    let result = {
        let _guard = lock(&ONE);
        catch_unwind(AssertUnwindSafe(|| tools::run(name, args)))
            .unwrap_or_else(|_| Err("Error interno del plugin. Hay detalles en su registro.".into()))
    };
    let (content, failed) = match result {
        Ok(tools::Output::Text(t)) => (json!({"type": "text", "text": t}), false),
        Ok(tools::Output::Png(p)) => {
            (json!({"type": "image", "data": base64::encode(&p), "mimeType": "image/png"}), false)
        }
        Err(e) => (json!({"type": "text", "text": e}), true),
    };
    Ok(json!({"content": [content], "isError": failed}))
}

fn dispatch(method: &str, params: &Map<String, Value>, r: &Request) -> Result<Value, RpcError> {
    let version = params.get("_meta").and_then(|m| m.get("io.modelcontextprotocol/protocolVersion"));
    let header = r.header("MCP-Protocol-Version");
    if version.is_none() && header.is_some_and(|h| MODERN.contains(&h)) {
        return Err(error(-32020, "Header mismatch: _meta has no protocol version", 400));
    }
    let modern = version.is_some();
    if let Some(v) = version {
        let v = v.as_str().unwrap_or_default();
        if !MODERN.contains(&v) {
            let mut e = error(-32022, "Unsupported protocol version", 400);
            e.body["data"] = json!({"supported": versions(), "requested": v});
            return Err(e);
        }
        if header != Some(v) || r.header("Mcp-Method") != Some(method) {
            return Err(error(-32020, "Header mismatch: MCP-Protocol-Version or Mcp-Method", 400));
        }
        if method == "tools/call" {
            let h = r.header("Mcp-Name").unwrap_or_default();
            let name = match h.strip_prefix("=?base64?").and_then(|h| h.strip_suffix("?=")) {
                Some(b) => base64::decode(b).and_then(|b| String::from_utf8(b).ok()).unwrap_or_default(),
                None => h.to_string(),
            };
            if params.get("name").and_then(Value::as_str) != Some(&name) {
                return Err(error(-32020, "Header mismatch: Mcp-Name", 400));
            }
        }
    }

    let (mut result, cache) = match method {
        "tools/list" => (json!({"tools": tools::schemas()}), true),
        "tools/call" => (call_tool(params)?, false),
        "server/discover" if modern => (
            json!({"supportedVersions": versions(), "capabilities": {"tools": {}},
                   "instructions": tools::INSTRUCTIONS}),
            true,
        ),
        "initialize" if !modern => {
            let asked = params.get("protocolVersion").and_then(Value::as_str).unwrap_or_default();
            let v = if LEGACY.contains(&asked) { asked } else { LEGACY[0] };
            return Ok(json!({"protocolVersion": v, "capabilities": {"tools": {}},
                             "serverInfo": info(), "instructions": tools::INSTRUCTIONS}));
        }
        "ping" if !modern => return Ok(json!({})),
        _ => return Err(error(-32601, "Method not found", if modern { 404 } else { 200 })),
    };
    if modern {
        result["resultType"] = json!("complete");
        result["_meta"] = json!({"io.modelcontextprotocol/serverInfo": info()});
        if cache {
            result["ttlMs"] = json!(0);
            result["cacheScope"] = json!("private");
        }
    }
    Ok(result)
}

fn reply(out: &mut TcpStream, code: u16, body: Option<&Value>, extra: &str) -> io::Result<()> {
    let reason = match code {
        200 => "OK",
        202 => "Accepted",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        411 => "Length Required",
        413 => "Content Too Large",
        _ => "Error",
    };
    let data = body.map(Value::to_string).unwrap_or_default();
    let kind = if body.is_some() { "Content-Type: application/json\r\n" } else { "" };
    let head = format!("HTTP/1.1 {code} {reason}\r\n{kind}{extra}Content-Length: {}\r\n\r\n", data.len());
    out.write_all(&[head.as_bytes(), data.as_bytes()].concat())?;
    out.flush()
}

/// Una pagina web abierta en el navegador no debe poder usar este servidor.
fn refuse(r: &Request, port: u16, token: &str) -> Option<u16> {
    let hosts = [format!("127.0.0.1:{port}"), format!("localhost:{port}")];
    let host_ok = r.header("Host").is_some_and(|h| hosts.iter().any(|x| x == h));
    let origin_ok = !r.has("Origin")
        || r.header("Origin").and_then(|o| o.strip_prefix("http://")).is_some_and(|o| hosts.iter().any(|x| x == o));
    if !host_ok || !origin_ok {
        return Some(403);
    }
    let given = r.header("Authorization").and_then(|a| a.strip_prefix("Bearer ")).unwrap_or_default();
    // Se comparan todos los bytes para no dar pistas con el tiempo de respuesta
    let differences = given.bytes().zip(token.bytes()).fold(0, |d, (a, b)| d | (a ^ b));
    if token.is_empty() || given.len() != token.len() || differences != 0 {
        return Some(401);
    }
    (r.path != "/mcp").then_some(404)
}

fn read_head(input: &mut BufReader<TcpStream>) -> io::Result<Option<Request>> {
    let bad = || io::Error::from(io::ErrorKind::InvalidData);
    let mut input = input.take(MAX_HEAD);
    let mut next = || -> io::Result<Option<String>> {
        let mut line = Vec::new();
        if input.read_until(b'\n', &mut line)? == 0 {
            return Ok(None);
        }
        if line.pop() != Some(b'\n') {
            return Err(bad());
        }
        if line.last() == Some(&b'\r') {
            line.pop();
        }
        String::from_utf8(line).map(Some).map_err(|_| bad())
    };
    let Some(first) = next()? else { return Ok(None) };
    let mut words = first.split(' ');
    let (Some(method), Some(path), Some("HTTP/1.1"), None) = (words.next(), words.next(), words.next(), words.next())
    else {
        return Err(bad());
    };
    let mut headers = Vec::new();
    loop {
        let line = next()?.ok_or_else(bad)?;
        if line.is_empty() {
            return Ok(Some(Request { method: method.into(), path: path.into(), headers }));
        }
        let (name, value) = line.split_once(':').ok_or_else(bad)?;
        if name.is_empty() || name.contains([' ', '\t']) {
            return Err(bad());
        }
        headers.push((name.into(), value.trim().into()));
    }
}

fn answer(body: &[u8], r: &Request) -> (u16, Option<Value>) {
    let fail = |id: Value, e: RpcError| (e.http, Some(json!({"jsonrpc": "2.0", "id": id, "error": e.body})));
    let Ok(m) = serde_json::from_slice::<Value>(body) else {
        return fail(Value::Null, error(-32700, "Parse error", 400));
    };
    let empty = Map::new();
    let params = match m.get("params") {
        None => &empty,
        Some(Value::Object(p)) => p,
        Some(_) => return fail(Value::Null, error(-32600, "Invalid request", 400)),
    };
    if !m.is_object() {
        return fail(Value::Null, error(-32600, "Invalid request", 400));
    }
    let (Some(id), Some(method)) = (m.get("id"), m.get("method").and_then(Value::as_str)) else {
        return (202, None); // notificacion
    };
    match dispatch(method, params, r) {
        Ok(x) => (200, Some(json!({"jsonrpc": "2.0", "id": id, "result": x}))),
        Err(e) => fail(id.clone(), e),
    }
}

fn serve(stream: TcpStream, port: u16, token: &str) -> io::Result<()> {
    stream.set_read_timeout(Some(Duration::from_secs(120)))?;
    stream.set_write_timeout(Some(Duration::from_secs(120)))?;
    stream.set_nodelay(true)?;
    let mut out = stream.try_clone()?;
    let mut input = BufReader::new(stream);
    const CLOSE: &str = "Connection: close\r\n";
    loop {
        let r = match read_head(&mut input) {
            Ok(Some(r)) => r,
            Ok(None) => return Ok(()),
            Err(e) if e.kind() == io::ErrorKind::InvalidData => return reply(&mut out, 400, None, CLOSE),
            Err(e) => return Err(e),
        };
        if let Some(code) = refuse(&r, port, token) {
            eprintln!("{} {} -> {code}", r.method, r.path.chars().take(100).collect::<String>());
            return reply(&mut out, code, None, CLOSE);
        }
        let size = match r.header("Content-Length").map(str::parse::<usize>) {
            _ if r.has("Transfer-Encoding") => None,
            Some(Ok(n)) => Some(n),
            None if r.method != "POST" && !r.has("Content-Length") => Some(0),
            _ => None,
        };
        let Some(size) = size else { return reply(&mut out, 411, None, CLOSE) };
        if size > MAX_BODY {
            return reply(&mut out, 413, None, CLOSE);
        }
        if r.header("Expect").is_some_and(|e| e.eq_ignore_ascii_case("100-continue")) {
            out.write_all(b"HTTP/1.1 100 Continue\r\n\r\n")?;
        }
        let mut body = vec![0; size];
        input.read_exact(&mut body)?;
        let close = r.header("Connection").is_some_and(|c| c.eq_ignore_ascii_case("close"));
        let extra = if close { CLOSE } else { "" };
        if r.method == "POST" {
            let (code, body) = answer(&body, &r);
            reply(&mut out, code, body.as_ref(), extra)?;
        } else {
            reply(&mut out, 405, None, &format!("Allow: POST\r\n{extra}"))?;
        }
        if close {
            return Ok(());
        }
    }
}

pub fn start(port: u16, token: &str) -> io::Result<()> {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, port))?;
    let port = listener.local_addr()?.port();
    let token: Arc<str> = token.into();
    thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(stream) = stream else {
                thread::sleep(Duration::from_millis(50));
                continue;
            };
            if CONNECTIONS.fetch_add(1, Ordering::SeqCst) >= MAX_CONNECTIONS {
                CONNECTIONS.fetch_sub(1, Ordering::SeqCst);
                continue;
            }
            let token = token.clone();
            thread::spawn(move || {
                let _ = catch_unwind(AssertUnwindSafe(|| serve(stream, port, &token)));
                CONNECTIONS.fetch_sub(1, Ordering::SeqCst);
            });
        }
    });
    Ok(())
}
