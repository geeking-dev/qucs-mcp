// SPDX-License-Identifier: GPL-2.0-or-later
//! Comunicacion con Qucs-S: JSON-RPC, un mensaje por linea, por la entrada y la salida estandar.
use serde_json::{json, Value};
use std::collections::HashMap;
use std::io::{self, BufRead, Write};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{sync_channel, SyncSender};
use std::sync::{Mutex, MutexGuard, OnceLock};
use std::time::Duration;

static NEXT: AtomicU64 = AtomicU64::new(1);

pub fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn waiting() -> MutexGuard<'static, HashMap<u64, SyncSender<Value>>> {
    static WAITING: OnceLock<Mutex<HashMap<u64, SyncSender<Value>>>> = OnceLock::new();
    lock(WAITING.get_or_init(Default::default))
}

fn send(mut message: Value) -> io::Result<()> {
    message["jsonrpc"] = json!("2.0");
    let mut out = io::stdout().lock();
    out.write_all(format!("{message}\n").as_bytes())?;
    out.flush()
}

/// Pide algo a Qucs-S y espera la respuesta. Se puede llamar desde cualquier hilo.
pub fn call(method: &str, params: Value) -> Result<Value, String> {
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    let (tx, rx) = sync_channel(1);
    waiting().insert(id, tx);
    let sent = send(json!({"id": id, "method": method, "params": params}));
    let reply = match sent {
        Ok(()) => rx.recv_timeout(Duration::from_secs(60)).map_err(|_| {
            "Qucs-S no responde. Quiza tenga un dialogo abierto esperando al usuario.".to_string()
        }),
        Err(e) => Err(format!("Se ha perdido la conexion con Qucs-S: {e}")),
    };
    waiting().remove(&id);
    let mut reply = reply?;
    match reply.get("error") {
        Some(e) => Err(e["message"].as_str().unwrap_or("Error de Qucs-S").to_string()),
        None => Ok(reply["result"].take()),
    }
}

/// Atiende a Qucs-S hasta que pida terminar o se cierre.
pub fn run(initialize: impl Fn(&Value) -> Result<Value, String>) {
    for line in io::stdin().lock().split(b'\n') {
        let Ok(line) = line else { break };
        let Ok(m) = serde_json::from_slice::<Value>(&line) else { continue };
        match m.get("method").and_then(Value::as_str) {
            None => {
                let tx = m["id"].as_u64().and_then(|id| waiting().remove(&id));
                if let Some(tx) = tx {
                    let _ = tx.send(m);
                }
            }
            Some("initialize") => {
                let reply = match initialize(&m["params"]) {
                    Ok(r) => json!({"id": m["id"], "result": r}),
                    Err(e) => json!({"id": m["id"], "error": {"code": -32000, "message": e}}),
                };
                if send(reply).is_err() {
                    break;
                }
            }
            Some("shutdown") => break,
            Some(_) => {}
        }
    }
}
