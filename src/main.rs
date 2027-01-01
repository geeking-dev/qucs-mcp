// SPDX-License-Identifier: GPL-2.0-or-later
//! Plugin MCP para Qucs-S. Lo arranca y lo cierra Qucs-S.
mod base64;
mod catalog;
mod circuit;
mod document;
mod qucs;
mod results;
mod server;
mod tools;

use serde_json::{json, Value};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

const DEFAULT_PORT: u16 = 47815;

/// Clave y puerto: se crean la primera vez y se mantienen para no tener que volver a conectar Claude.
fn settings(dir: &Path) -> Result<Value, String> {
    let file = dir.join("settings.json");
    let mut s = fs::read(&file)
        .ok()
        .and_then(|t| serde_json::from_slice::<Value>(&t).ok())
        .filter(Value::is_object)
        .unwrap_or_else(|| json!({}));
    if s["token"].as_str().map_or(0, str::len) < 20 {
        let mut key = [0u8; 32];
        getrandom::fill(&mut key).map_err(|e| e.to_string())?;
        s["token"] = json!(base64::encode_url(&key));
    }
    if s.get("port").is_none_or(Value::is_null) {
        s["port"] = json!(DEFAULT_PORT);
    }
    let save = || -> std::io::Result<()> {
        fs::create_dir_all(dir)?;
        let mut o = fs::OpenOptions::new();
        o.write(true).create(true).truncate(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
        let mut f = o.open(&file)?;
        // El modo de arriba solo vale al crearlo, y el archivo puede venir de antes
        #[cfg(unix)]
        f.set_permissions(std::os::unix::fs::PermissionsExt::from_mode(0o600))?;
        f.write_all(format!("{s:#}\n").as_bytes())
    };
    save().map_err(|e| format!("No puedo escribir {}: {e}", file.display()))?;
    Ok(s)
}

fn expand_home(path: &str) -> PathBuf {
    if let Some(rest) = path.strip_prefix("~/").or_else(|| path.strip_prefix("~\\")) {
        if let Some(home) = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }) {
            return Path::new(&home).join(rest);
        }
    }
    PathBuf::from(path)
}

fn initialize(p: &Value) -> Result<Value, String> {
    let text = |k: &str| p[k].as_str().map(str::to_string).ok_or(format!("Falta {k}"));
    let conf = settings(Path::new(&text("dataDir")?))?;
    let work = match conf["workdir"].as_str().filter(|w| !w.is_empty()) {
        Some(w) => expand_home(w),
        None => Path::new(&text("workspace")?).join("mcp"),
    };
    tools::configure(tools::Config {
        qucs: text("executable")?.into(),
        ngspice: text("ngspice")?.into(),
        version: text("version")?,
        work: work.clone(),
    });
    let es = p["language"].as_str().is_some_and(|l| l.starts_with("es"));
    let port = conf["port"].as_u64().and_then(|n| u16::try_from(n).ok()).ok_or("El puerto no es valido")?;
    let token = conf["token"].as_str().unwrap_or_default();
    if server::start(port, token).is_err() {
        return Ok(json!({"status": if es {
            format!("El puerto {port} esta ocupado. Lo normal es que haya otra ventana de Qucs-S con el plugin \
                     activo: Claude esta conectado a esa.")
        } else {
            format!("Port {port} is in use. Most likely another Qucs-S window has this plugin on: Claude is \
                     connected to that one.")
        }}));
    }
    let cmd = format!(
        "claude mcp add --transport http --scope user qucs-s http://127.0.0.1:{port}/mcp \
         --header \"Authorization: Bearer {token}\""
    );
    let work = work.display();
    let status = if es {
        format!("Funcionando. Para conectar Claude Code, ejecuta esto una sola vez en un terminal:\n\n{cmd}\n\n\
                 Los circuitos nuevos se guardan en:\n{work}")
    } else {
        format!("Running. To connect Claude Code, run this once in a terminal:\n\n{cmd}\n\n\
                 New circuits are saved in:\n{work}")
    };
    Ok(json!({"status": status, "copy": cmd}))
}

fn main() {
    qucs::run(initialize);
    // Puede haber hilos del servidor ocupados: no se les espera
    std::process::exit(0);
}
