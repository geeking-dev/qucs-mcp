// SPDX-License-Identifier: GPL-2.0-or-later
//! Herramientas que ve Claude. Sus descripciones estan en tools.json.
use crate::catalog::{self, KINDS};
use crate::circuit::{build, check, Schematic};
use crate::document::{edit, is_item, sections, Document};
use crate::{base64, qucs, results};
use serde_json::{json, Map, Value};
use std::collections::{HashMap, HashSet};
use std::ffi::OsStr;
use std::fs;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

pub const INSTRUCTIONS: &str = "Crea, edita y simula circuitos en la ventana de Qucs-S que el usuario tiene abierta. \
Para un circuito nuevo: list_components, create_circuit, render_schematic para revisar el dibujo, simulate y \
measure. El circuito nuevo va en el esquema abierto si esta vacio; llama siempre \
a create_circuit sin preguntar antes, y pregunta donde lo quiere solo si la respuesta lo pide, cada vez que lo pida. \
No supongas lo que hay en la ventana por lo anterior de la conversacion: el usuario puede haberla cambiado o cerrado. \
render_schematic, simulate y measure, sin file, trabajan sobre el esquema de la ventana tal como se ve, guardado o no. Compara siempre lo medido con el objetivo y corrige antes de darlo por bueno. \
Di que modelos son ideales. Si el usuario habla del esquema que tiene abierto, usa live_read y live_edit. \
Nada de lo que haces en la ventana se guarda en su archivo: se deshace con Ctrl+Z y lo guarda el usuario.";

/// Archivos que un esquema puede necesitar a su lado
const SIBLINGS: &[&str] = &["sch", "lib", "cir", "ckt", "inc", "mod", "sp", "s1p", "s2p", "va"];
const ANALYSES: &[&str] = &["tran", "ac", "op", "dc"];
/// En la carpeta de resultados, la version del esquema de la ventana que se simulo
const REVISION: &str = "revision.txt";

pub struct Config {
    pub qucs: PathBuf,
    pub ngspice: PathBuf,
    pub version: String,
    pub work: PathBuf,
}

static CONFIG: OnceLock<Config> = OnceLock::new();

pub fn configure(c: Config) {
    let _ = CONFIG.set(c);
}

fn config() -> &'static Config {
    CONFIG.get().expect("el servidor arranca despues de configurar")
}

pub enum Output {
    Text(String),
    Png(Vec<u8>),
}

type Answer = Result<String, String>;

// ---------------------------------------------------------------- registro
pub fn schemas() -> &'static Value {
    static SCHEMAS: OnceLock<Value> = OnceLock::new();
    SCHEMAS.get_or_init(|| serde_json::from_str(include_str!("tools.json")).expect("tools.json es valido"))
}

fn schema(name: &str) -> Option<&'static Value> {
    schemas().as_array()?.iter().find(|t| t["name"] == name).map(|t| &t["inputSchema"])
}

pub fn exists(name: &str) -> bool {
    schema(name).is_some()
}

fn fits(v: &Value, s: &Value) -> bool {
    match s["type"].as_str() {
        Some("string") => v.is_string(),
        Some("integer") => v.is_i64() || v.is_u64(),
        Some("number") => v.is_number(),
        Some("boolean") => v.is_boolean(),
        Some("object") => v.is_object(),
        Some("array") => v.as_array().is_some_and(|a| a.iter().all(|x| fits(x, &s["items"]))),
        _ => false,
    }
}

/// Argumentos ya comprobados contra el esquema de la herramienta
struct Args<'a>(&'a Map<String, Value>);

impl<'a> Args<'a> {
    fn get(&self, k: &str) -> Option<&'a Value> {
        self.0.get(k).filter(|v| !v.is_null())
    }

    fn text(&self, k: &str) -> &'a str {
        self.get(k).and_then(Value::as_str).unwrap_or_default()
    }

    fn number(&self, k: &str) -> Option<f64> {
        self.get(k).and_then(Value::as_f64)
    }

    fn flag(&self, k: &str, default: bool) -> bool {
        self.get(k).and_then(Value::as_bool).unwrap_or(default)
    }

    fn list(&self, k: &str) -> &'a [Value] {
        self.get(k).and_then(Value::as_array).map_or(&[], Vec::as_slice)
    }

    fn texts(&self, k: &str) -> Vec<String> {
        self.list(k).iter().filter_map(Value::as_str).map(str::to_string).collect()
    }
}

pub fn run(name: &str, args: &Map<String, Value>) -> Result<Output, String> {
    let input = schema(name).ok_or("No existe esa herramienta")?;
    let known = input["properties"].as_object().ok_or("Herramienta mal descrita")?;
    for (k, v) in args {
        let s = known.get(k).ok_or_else(|| format!("Argumento desconocido: {k}"))?;
        if !v.is_null() && !fits(v, s) {
            let item = s["items"]["type"].as_str().map_or(String::new(), |t| format!(" de {t}"));
            return Err(format!("{k} debe ser de tipo {}{item}", s["type"].as_str().unwrap_or("?")));
        }
    }
    for k in input["required"].as_array().into_iter().flatten().filter_map(Value::as_str) {
        if args.get(k).is_none_or(Value::is_null) {
            return Err(format!("Falta el argumento {k}"));
        }
    }
    let a = Args(args);
    let file = a.text("file");
    let text = match name {
        "list_components" => list_components(a.text("type")),
        "create_circuit" => create_circuit(&a),
        "get_netlist" => netlist(&Source::new(file)?.sch),
        "read_schematic" => read_schematic(file),
        "render_schematic" => return render_schematic(file).map(Output::Png),
        "simulate" => simulate(file, a.get("timeout_s").and_then(Value::as_i64).unwrap_or(180)),
        "measure" => measure(&a),
        "live_read" => live_get().map(|d| describe(&d)),
        "live_edit" => live_edit(&a),
        "live_copy" => live_copy(file),
        "live_open" => {
            open(&existing(file)?)?;
            Ok("Abierto en Qucs-S".into())
        }
        _ => Err("No existe esa herramienta".into()),
    };
    text.map(Output::Text)
}

// ---------------------------------------------------------------- archivos y programas
fn because(what: &str) -> impl Fn(io::Error) -> String + '_ {
    move |e| format!("{what}: {e}")
}

/// Ruta real, sin el prefijo \\?\ que Windows anade y que otros programas no entienden
fn canonical(p: &Path) -> io::Result<PathBuf> {
    let full = p.canonicalize()?;
    if cfg!(windows) {
        let text = full.to_string_lossy();
        if let Some(rest) = text.strip_prefix(r"\\?\UNC\") {
            return Ok(format!(r"\\{rest}").into());
        }
        if let Some(rest) = text.strip_prefix(r"\\?\") {
            return Ok(rest.into());
        }
    }
    Ok(full)
}

/// Ruta de un .sch dentro de la carpeta de trabajo
fn path_in(work: &Path, name: &str) -> Result<PathBuf, String> {
    fs::create_dir_all(work).map_err(because("No puedo crear la carpeta de trabajo"))?;
    let work = canonical(work).map_err(because("No puedo usar la carpeta de trabajo"))?;
    let joined = work.join(name);
    let outside = || format!("Ruta fuera de la carpeta de trabajo {}", work.display());
    let (Some(parent), Some(file)) = (joined.parent(), joined.file_name()) else { return Err(outside()) };
    if joined.extension() != Some(OsStr::new("sch")) {
        return Err("El archivo debe terminar en .sch".into());
    }
    if file.to_string_lossy().contains([':', '"', '<', '>', '\n', '\r']) {
        return Err("El nombre del archivo tiene caracteres no validos".into());
    }
    let mut p = canonical(parent).map_err(|_| format!("No existe la carpeta de {name}"))?.join(file);
    if p.is_symlink() {
        p = canonical(&p).map_err(|_| outside())?;
    }
    if p.starts_with(&work) { Ok(p) } else { Err(outside()) }
}

fn path(name: &str) -> Result<PathBuf, String> {
    path_in(&config().work, name)
}

fn existing(name: &str) -> Result<PathBuf, String> {
    let p = path(name)?;
    if p.is_file() { Ok(p) } else { Err(format!("No existe {}", p.display())) }
}

/// Carpeta temporal que se borra sola
struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Result<TempDir, String> {
        let mut key = [0u8; 12];
        getrandom::fill(&mut key).map_err(|e| e.to_string())?;
        let p = std::env::temp_dir().join(format!("qucs-mcp-{}", base64::encode_url(&key)));
        let mut b = fs::DirBuilder::new();
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut b, 0o700);
        b.create(&p).map_err(because("No puedo crear una carpeta temporal"))?;
        Ok(TempDir(p))
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

struct Finished {
    ok: bool,
    out: String,
    err: String,
}

enum Trouble {
    Missing,
    Timeout,
    Other(io::Error),
}

/// Ejecuta un programa sin ventana y con limite de tiempo
fn execute(mut c: Command, limit: Duration) -> Result<Finished, Trouble> {
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(&mut c, 0x0800_0000); // CREATE_NO_WINDOW
    c.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = c.spawn().map_err(|e| match e.kind() {
        io::ErrorKind::NotFound => Trouble::Missing,
        _ => Trouble::Other(e),
    })?;
    fn drain(r: Option<impl Read + Send + 'static>) -> thread::JoinHandle<String> {
        thread::spawn(move || {
            let mut b = Vec::new();
            if let Some(mut r) = r {
                let _ = r.read_to_end(&mut b);
            }
            String::from_utf8_lossy(&b).into_owned()
        })
    }
    let (out, err) = (drain(child.stdout.take()), drain(child.stderr.take()));
    let start = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(s)) => break s,
            Ok(None) if start.elapsed() < limit => thread::sleep(Duration::from_millis(10)),
            other => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(other.map_or_else(Trouble::Other, |_| Trouble::Timeout));
            }
        }
    };
    Ok(Finished { ok: status.success(), out: out.join().unwrap_or_default(), err: err.join().unwrap_or_default() })
}

/// Usa el mismo ejecutable que esta abierto, por linea de comandos
fn run_qucs(args: &[&OsStr]) -> Result<(), String> {
    let mut c = Command::new(&config().qucs);
    c.args(args);
    let r = execute(c, Duration::from_secs(90)).map_err(|e| match e {
        Trouble::Missing => "No encuentro el ejecutable de Qucs-S".to_string(),
        Trouble::Timeout => "Qucs-S no ha terminado a tiempo".into(),
        Trouble::Other(e) => format!("No puedo ejecutar Qucs-S: {e}"),
    })?;
    let errors: Vec<&str> = r.err.lines().filter(|l| l.starts_with("Error")).collect();
    if r.ok && errors.is_empty() {
        return Ok(());
    }
    let tail: String = r.err.chars().skip(r.err.chars().count().saturating_sub(800)).collect();
    Err(format!("Qucs-S ha fallado: {}", if errors.is_empty() { tail } else { errors.join("; ") }))
}

fn read_text(p: &Path) -> Answer {
    let b = fs::read(p).map_err(because("No puedo leer el archivo"))?;
    Ok(String::from_utf8_lossy(&b).into_owned())
}

fn write_text(p: &Path, text: &str) -> Result<(), String> {
    fs::write(p, text).map_err(|e| format!("No puedo escribir {}: {e}", p.display()))
}

fn netlist(sch: &Path) -> Answer {
    let t = TempDir::new()?;
    let out = t.0.join("n.cir");
    run_qucs(&["-n".as_ref(), "--ngspice".as_ref(), "-i".as_ref(), sch.as_ref(), "-o".as_ref(), out.as_ref()])?;
    let s = read_text(&out)?;
    if s.lines().filter(|l| !l.trim().is_empty()).count() < 3 {
        return Err("Qucs-S ha devuelto un netlist vacio".into());
    }
    Ok(s)
}

/// Los subcircuitos y bibliotecas se buscan junto al esquema
fn copy_siblings(origin: &Path, target: &Path) {
    for f in origin.parent().and_then(|p| fs::read_dir(p).ok()).into_iter().flatten().flatten() {
        let p = f.path();
        let ext = p.extension().unwrap_or_default().to_string_lossy().to_lowercase();
        let small = fs::metadata(&p).is_ok_and(|m| m.is_file() && m.len() < 2_000_000);
        if small && SIBLINGS.contains(&ext.as_str()) {
            let _ = fs::copy(&p, target.join(f.file_name()));
        }
    }
}

fn backup(sch: &Path) -> Result<(), String> {
    if sch.exists() {
        fs::copy(sch, sch.with_extension("sch.bak")).map_err(because("No puedo guardar la copia .bak"))?;
    }
    Ok(())
}

// ---------------------------------------------------------------- circuitos en archivo
fn list_components(name: &str) -> Answer {
    if !name.is_empty() {
        let all = || KINDS.iter().map(|k| k.name).collect::<Vec<_>>().join(", ");
        let k = catalog::kind(name).ok_or_else(|| format!("Tipos: {}", all()))?;
        let props: Map<String, Value> =
            catalog::properties(k.model).iter().map(|p| (p.0.to_string(), json!(p.1))).collect();
        return Ok(Value::from(props).to_string());
    }
    let mut out = String::new();
    for k in KINDS {
        let pins: Vec<String> = k.pins.iter().map(|(n, p)| format!("{n} {p:?}")).collect();
        let props: Vec<&str> = catalog::properties(k.model).iter().take(7).map(|p| p.0).collect();
        out += &format!("{}: pines sin girar {}; propiedades {}\n", k.name, pins.join(", "), props.join(", "));
    }
    Ok(out
        + "Las fuentes usan rot=1 por defecto (+ arriba). R, C, L con rot=1: pin 2 arriba, pin 1 abajo.\n\
           D con rot=1: anodo arriba; rot=3: catodo arriba. La red gnd coloca el simbolo de masa sola.\n\
           OpAmp es ideal: ganancia G y salida limitada a +-Umax, referida a masa.")
}

/// Codigo de la ultima pregunta al usuario. Vale para un solo circuito.
static ASKED: Mutex<Option<String>> = Mutex::new(None);

fn create_circuit(a: &Args) -> Answer {
    let (place, said) = (a.text("where"), !a.text("user_said").trim().is_empty());
    if !["", "replace", "beside", "new"].contains(&place) {
        return Err("where debe ser replace, beside o new".into());
    }
    let d = match qucs::call("schematic.get", json!({})) {
        Ok(shown) => Document::read(&shown)?,
        // Sin un esquema a la vista solo se puede crear un archivo
        Err(e) if ["replace", "beside"].contains(&place) => return Err(e),
        Err(_) => return create_file(a),
    };
    if d.is_empty() {
        if place == "new" && !said {
            return Err("No he cambiado nada. Repite sin where: el esquema abierto esta vacio y el circuito va ahi, aunque su \
                        archivo guarde otro (la ventana no se guarda sola y se recupera con Ctrl+Z). Usa where=\"new\" solo \
                        si el usuario ha pedido otro archivo, con sus palabras en user_said."
                .into());
        }
        // Qucs-S cierra solo el esquema vacio y sin nombre al abrir otro
        return if place == "new" || d.path.is_none() { create_file(a) } else { draw(a, &d) };
    }
    let asked = qucs::lock(&ASKED).take();
    if place.is_empty() || !said || asked.is_none() || asked.as_deref() != Some(a.text("code")) {
        let mut key = [0u8; 4];
        getrandom::fill(&mut key).map_err(|e| e.to_string())?;
        let code = base64::encode_url(&key);
        *qucs::lock(&ASKED) = Some(code.clone());
        return Err(format!(
            "PREGUNTA AL USUARIO donde quiere este circuito. El esquema abierto ({}) ya tiene contenido y no he cambiado nada.\n\
             Pregunta aunque ya respondiera lo mismo para otro circuito: cada respuesta vale solo para uno. No hace falta \
             solo si lo ha dicho en la peticion de este circuito o ha pedido expresamente hacerlo siempre igual.\n\
             Opciones: dibujarlo al lado de lo que hay (where=\"beside\"), sustituir lo que hay (\"replace\", se recupera con \
             Ctrl+Z) o crearlo en un archivo nuevo (\"new\").\n\
             Despues repite la llamada con where, user_said (sus palabras sobre este circuito) y code=\"{code}\", que vale \
             una vez.",
            d.path.as_deref().unwrap_or("sin guardar")
        ));
    }
    match place {
        "replace" => draw(a, &d),
        "beside" => draw_beside(a, &d),
        _ => create_file(a),
    }
}

fn build_from(a: &Args) -> Result<Schematic, String> {
    build(a.list("components"), &a.texts("label_nets"), a.list("analyses"), a.list("plots"), a.text("title"))
}

/// Dibuja el circuito en la ventana, en lugar de lo que haya
fn draw(a: &Args, d: &Document) -> Answer {
    let s = build_from(a)?;
    let empty = d.clone().cleared();
    apply_drawing(d, &empty.with_added([&s.components, &s.wires, &s.diagrams, &s.paintings]), &s, "Dibujado en")
}

/// Dibuja el circuito a la derecha de lo que hay, sin unirlo: cambia los nombres que coincidan
fn draw_beside(a: &Args, d: &Document) -> Answer {
    let (right, top) = d.corner();
    let (mut parts, mut nets) = d.used_names();
    let mut components = a.list("components").to_vec();
    let mut new_nets: Vec<String> = Vec::new();
    for c in &components {
        for n in c["pins"].as_object().into_iter().flat_map(|p| p.values()).filter_map(Value::as_str) {
            if !new_nets.iter().any(|x| x == n) {
                new_nets.push(n.into());
            }
        }
    }
    let new_parts: Vec<String> = components.iter().filter_map(|c| c["name"].as_str()).map(str::to_string).collect();
    let fixed = |n: &str| n.eq_ignore_ascii_case("gnd") || n.starts_with('_');
    let net_names = rename(new_nets.iter().filter(|n| !fixed(n)), &mut nets);
    let part_names = rename(new_parts.iter(), &mut parts);

    let at = |c: &Value, i: usize| c["at"][i].as_i64();
    let left = components.iter().filter_map(|c| at(c, 0)).min().ok_or("Falta at en los componentes")?;
    let high = components.iter().filter_map(|c| at(c, 1)).min().ok_or("Falta at en los componentes")?;
    let round = |n: i64| n.div_euclid(10) * 10;
    let (dx, dy) = (round(i64::from(right) + 250 - left), round(i64::from(top) - high));
    for c in &mut components {
        if let (Some(x), Some(y)) = (at(c, 0), at(c, 1)) {
            c["at"] = json!([x + dx, y + dy]);
        }
        if let Some(n) = c["name"].as_str().and_then(|n| part_names.get(n)) {
            c["name"] = json!(n);
        }
        for n in c.get_mut("pins").and_then(Value::as_object_mut).into_iter().flat_map(|p| p.values_mut()) {
            if let Some(new) = n.as_str().and_then(|n| net_names.get(n)) {
                *n = json!(new);
            }
        }
    }
    let labels: Vec<String> =
        a.texts("label_nets").into_iter().map(|n| net_names.get(&n).cloned().unwrap_or(n)).collect();
    let mut plots = a.list("plots").to_vec();
    for v in plots.iter_mut().filter_map(|p| p["vectors"].as_array_mut()).flatten() {
        let Some(text) = v.as_str() else { continue };
        let names = if text.to_lowercase().starts_with("i(") { &part_names } else { &net_names };
        let inner = text.get(2..text.len().saturating_sub(1)).unwrap_or_default();
        if let Some((_, new)) = names.iter().find(|n| n.0.eq_ignore_ascii_case(inner)) {
            *v = json!(format!("{}{new})", &text[..2]));
        }
    }
    // Qucs-S simula todo el esquema a la vez: los analisis que ya hay valen para los dos circuitos
    let mut notes = Vec::new();
    let mut analyses = Vec::new();
    for x in a.list("analyses") {
        let model = match x["type"].as_str() {
            Some("tran") => ".TR",
            Some("ac") => ".AC",
            _ => ".DC",
        };
        match d.components.iter().find(|c| c.model == model) {
            Some(c) => {
                let props: Vec<String> = c.props.iter().filter(|p| p.2).map(|p| format!("{}={}", p.0, p.1)).collect();
                notes.push(format!(
                    "Se usa la simulacion {} que ya habia ({}); si no sirve para los dos circuitos, cambiala con live_edit y set_props.",
                    c.name,
                    props.join(", ")
                ));
            }
            None => analyses.push(x.clone()),
        }
    }
    let mut changed: Vec<String> = part_names.iter().map(|(a, b)| format!("{a} es {b}")).collect();
    changed.extend(net_names.iter().map(|(a, b)| format!("la red {a} es {b}")));
    changed.sort_unstable();
    if !changed.is_empty() {
        notes.push(format!("Nombres cambiados porque ya se usaban: {}.", changed.join(", ")));
    }

    let mut s = build(&components, &labels, &analyses, &plots, a.text("title"))?;
    let start = |w: &String| {
        let mut n = w.trim_start_matches('<').split(' ').filter_map(|n| n.parse::<i32>().ok());
        n.next().into_iter().chain(n.nth(1)).min()
    };
    if s.wires.iter().filter_map(start).any(|x| x <= right) {
        return Err("No he podido cablearlo sin invadir el circuito que ya hay; no he cambiado nada".into());
    }
    s.notes.extend(notes);
    let content = d.with_added([&s.components, &s.wires, &s.diagrams, &s.paintings]);
    apply_drawing(d, &content, &s, "Dibujado a la derecha de lo que habia, sin unirlo, en")
}

/// Nombres nuevos para los que ya estan en uso: R1 pasa a R2, out pasa a out2
fn rename<'a>(names: impl Iterator<Item = &'a String> + Clone, used: &mut HashSet<String>) -> HashMap<String, String> {
    let taken = used.clone();
    used.extend(names.clone().map(|n| n.to_lowercase()));
    let mut out = HashMap::new();
    for n in names.filter(|n| taken.contains(&n.to_lowercase())) {
        let base = n.trim_end_matches(|c: char| c.is_ascii_digit());
        let free = (2..).map(|i| format!("{base}{i}")).find(|x| !used.contains(&x.to_lowercase()));
        let free = free.expect("siempre queda un numero libre");
        used.insert(free.to_lowercase());
        out.insert(n.clone(), free);
    }
    out
}

/// Aviso para las versiones de Qucs-S que no saben ajustar la vista
fn out_of_view(applied: &Value) -> &'static str {
    if applied["showAll"] == json!(true) {
        ""
    } else {
        " Puede quedar fuera de la vista: di al usuario que pulse 0 (Ver > Ver todo)."
    }
}

fn apply_drawing(d: &Document, content: &str, s: &Schematic, done: &str) -> Answer {
    let t = TempDir::new()?;
    if let Some(p) = &d.path {
        copy_siblings(Path::new(p), &t.0);
    }
    let f = t.0.join("zz_live_check.sch");
    write_text(&f, &as_file(content, "live"))?;
    let bad = check(&s.parts, &netlist(&f)?);
    if !bad.is_empty() {
        let bad = bad[..bad.len().min(8)].join("; ");
        return Err(format!("Las conexiones no coinciden, no he cambiado nada: {bad}"));
    }
    let new = qucs::call("schematic.apply", json!({"revision": d.revision, "content": content, "showAll": true}))?;
    Ok(format!(
        "{done} el esquema abierto ({}), sin guardar. {} componentes, conexiones verificadas con Qucs-S. {} \
         Para simularlo, medirlo o verlo usa simulate, measure y render_schematic sin file.{}",
        d.path.as_deref().unwrap_or("sin guardar"),
        s.parts.len(),
        s.notes.join(" "),
        out_of_view(&new)
    ))
}

fn create_file(a: &Args) -> Answer {
    if a.text("file").is_empty() {
        return Err("Falta file: el nombre del archivo nuevo".into());
    }
    let sch = path(a.text("file"))?;
    let base = sch.file_stem().unwrap_or_default().to_string_lossy();
    if sch.exists() && !a.flag("overwrite", false) {
        return Err(format!("{base}.sch ya existe. Usa overwrite=true (se guarda copia .bak)."));
    }
    let s = build_from(a)?;
    let section = |name: &str, lines: &[String]| {
        let body: String = lines
            .iter()
            .map(|l| if l.starts_with(['\t', ' ']) { format!("{l}\n") } else { format!("  {l}\n") })
            .collect();
        format!("<{name}>\n{body}</{name}>\n")
    };
    let [l, t, r, b] = s.view;
    let text = format!(
        "<Qucs Schematic {}>\n<Properties>\n  <View={l},{t},{r},{b},1,0,0>\n  <Grid=10,10,1>\n  \
         <DataSet={base}.dat>\n  <DataDisplay={base}.dpl>\n  <OpenDisplay=0>\n  <Script={base}.m>\n  \
         <RunScript=0>\n  <showFrame=0>\n  <FrameText0=Title>\n  <FrameText1=Drawn By:>\n  <FrameText2=Date:>\n  \
         <FrameText3=Revision:>\n</Properties>\n<Symbol>\n</Symbol>\n{}{}{}{}",
        config().version,
        section("Components", &s.components),
        section("Wires", &s.wires),
        section("Diagrams", &s.diagrams),
        section("Paintings", &s.paintings),
    );
    let tmp = sch.with_file_name(format!(".{base}.tmp.sch"));
    let save = || -> Result<(), String> {
        write_text(&tmp, &text)?;
        let bad = check(&s.parts, &netlist(&tmp)?);
        if !bad.is_empty() {
            let bad = bad[..bad.len().min(8)].join("; ");
            return Err(format!("Las conexiones no coinciden, no he guardado el esquema: {bad}"));
        }
        backup(&sch)?;
        fs::rename(&tmp, &sch).map_err(because("No puedo guardar el esquema"))
    };
    let saved = save();
    let _ = fs::remove_file(&tmp);
    saved?;
    let mut out = format!(
        "Guardado {}. {} componentes, conexiones verificadas con Qucs-S. {}",
        sch.display(),
        s.parts.len(),
        s.notes.join(" ")
    );
    if a.flag("show", true) {
        out += &match open(&sch) {
            Ok(()) => " Abierto en la ventana de Qucs-S.".to_string(),
            Err(e) => format!(" No se ha podido mostrar en la ventana: {e}"),
        };
    }
    Ok(out)
}

fn open(sch: &Path) -> Result<(), String> {
    qucs::call("document.open", json!({"path": sch.to_string_lossy()})).map(|_| ())
}

fn read_schematic(file: &str) -> Answer {
    Ok(read_text(&existing(file)?)?.chars().take(60_000).collect())
}

fn render_schematic(file: &str) -> Result<Vec<u8>, String> {
    let source = Source::new(file)?;
    // Los datos de las graficas de la ventana, junto a la copia
    if let Some(origin) = source.live.as_ref().and_then(shown_path) {
        if let Some(name) = read_text(&origin)?.lines().find_map(|l| dataset_name(l)) {
            let _ = fs::copy(origin.with_file_name(format!("{name}.ngspice")), source.sch.with_file_name("live.dat.ngspice"));
        }
    }
    let t = TempDir::new()?;
    let out = t.0.join("s.png");
    run_qucs(&["-p".as_ref(), "-i".as_ref(), source.sch.as_ref(), "-o".as_ref(), out.as_ref()])?;
    fs::read(&out).map_err(because("Qucs-S no ha creado la imagen"))
}

/// Analisis del netlist que se ejecutan; cualquier otra orden se ignora
fn analysis_commands(control: &str) -> Vec<(&'static str, &str)> {
    let mut out: Vec<(&'static str, &str)> = Vec::new();
    for l in control.lines().map(str::trim) {
        let word = l.split_whitespace().next().unwrap_or_default();
        let kind = ANALYSES.iter().find(|k| k.eq_ignore_ascii_case(word));
        if let Some(k) = kind.filter(|k| !l.contains([';', '`', '$', '|', '&', '<', '>']) && !out.iter().any(|o| o.0 == **k)) {
            out.push((k, l));
        }
    }
    out
}

/// Esquema con el que trabajan las herramientas: un archivo, o una copia de lo que hay en la ventana
struct Source {
    sch: PathBuf,
    results: PathBuf,
    live: Option<Value>,
    _dir: Option<TempDir>,
}

impl Source {
    /// Sin nombre, o con el del esquema que esta a la vista, usa la ventana
    fn new(file: &str) -> Result<Source, String> {
        let asked = if file.is_empty() { None } else { Some(path(file)?) };
        if let Some(sch) = asked {
            let status = qucs::call("document.status", json!({})).unwrap_or_default();
            if shown_path(&status).as_ref() != Some(&sch) {
                let sch = existing(file)?;
                return Ok(Source { results: sch.with_extension("results"), sch, live: None, _dir: None });
            }
        }
        let live = qucs::call("schematic.get", json!({}))?;
        let origin = shown_path(&live);
        let dir = TempDir::new()?;
        if let Some(p) = &origin {
            copy_siblings(p, &dir.0);
        }
        let sch = dir.0.join("zz_live.sch");
        write_text(&sch, &as_file(live["content"].as_str().unwrap_or_default(), "live"))?;
        Ok(Source { sch, results: live_results(origin.as_deref())?, live: Some(live), _dir: Some(dir) })
    }
}

/// Archivo del esquema que esta a la vista, si tiene
fn shown_path(status: &Value) -> Option<PathBuf> {
    status["path"].as_str().filter(|p| !p.is_empty()).and_then(|p| canonical(Path::new(p)).ok())
}

/// Los resultados van siempre a la carpeta de trabajo, aunque el esquema este en otra
fn live_results(origin: Option<&Path>) -> Result<PathBuf, String> {
    let base = path("ventana.sch")?;
    Ok(match origin {
        Some(p) if base.parent().is_some_and(|w| p.starts_with(w)) => p.with_extension("results"),
        Some(p) => {
            let mut h = DefaultHasher::new();
            p.hash(&mut h);
            base.with_file_name(format!("ventana-{:016x}.results", h.finish()))
        }
        None => base.with_extension("results"),
    })
}

fn simulate(file: &str, timeout: i64) -> Answer {
    let source = Source::new(file)?;
    let net = netlist(&source.sch)?;
    let (head, rest) = net.split_once(".control").unwrap_or((&net, ""));
    let commands = analysis_commands(rest);
    if commands.is_empty() {
        return Err("El esquema no tiene ningun analisis tran, ac, op o dc".into());
    }
    let dir = &source.results;
    fs::create_dir_all(dir).map_err(because("No puedo crear la carpeta de resultados"))?;
    for k in ANALYSES {
        let _ = fs::remove_file(dir.join(format!("{k}.raw")));
    }
    let revision = source.live.as_ref().and_then(|l| l["revision"].as_str()).unwrap_or_default();
    write_text(&dir.join(REVISION), revision)?;
    let orders: String = commands.iter().map(|(k, c)| format!("{c}\nwrite {k}.raw all\n")).collect();
    write_text(
        &dir.join("sim.cir"),
        &format!("{head}.control\nset filetype=binary\n{orders}quit\n.endc\n.end\n"),
    )?;
    let mut c = Command::new(&config().ngspice);
    c.args(["-b", "sim.cir"]).current_dir(dir);
    let r = execute(c, Duration::from_secs(timeout.clamp(5, 1800) as u64)).map_err(|e| match e {
        Trouble::Missing => "No encuentro ngspice. Revisa su ruta en Simulation > Simulators Settings.".to_string(),
        Trouble::Timeout => format!("ngspice ha superado {timeout} s. Reduce Stop o aumenta MaxStep."),
        Trouble::Other(e) => format!("No puedo ejecutar ngspice: {e}"),
    })?;
    let log = r.out + &r.err;
    write_text(&dir.join("ngspice.log"), &log)?;

    let mut out = Vec::new();
    let mut runs = Vec::new();
    for (k, command) in commands {
        let f = dir.join(format!("{k}.raw"));
        if !f.is_file() {
            out.push(format!("{k}: SIN RESULTADOS"));
            continue;
        }
        let v = results::read_raw(&f)?;
        let x = &v[0].1;
        let end = x[x.len() - 1].0;
        let span = if ["tran", "ac"].contains(&k) { format!(", hasta {}", brief(end.abs())) } else { String::new() };
        let names: Vec<&str> = v.iter().map(|v| v.0.as_str()).collect();
        out.push(format!("{k}: {} puntos{span}; vectores: {}", x.len(), names.join(", ")));
        let want = command.split_whitespace().nth(2).and_then(|w| w.parse::<f64>().ok());
        if let Some(w) = want.filter(|w| k == "tran" && end < 0.999 * w) {
            out.push(format!("ATENCION: el transitorio se detuvo antes de {w} s"));
        }
        runs.push((k, v));
    }
    out.push(show_results(&source, rest, &runs).unwrap_or_else(|e| format!("Las graficas del esquema no se han actualizado: {e}")));
    let hints = ["error", "warning", "singular", "too small", "abort"];
    let warnings: Vec<&str> = log
        .lines()
        .filter(|l| hints.iter().any(|h| l.to_lowercase().contains(h)))
        .map(str::trim)
        .take(12)
        .collect();
    out.push(if warnings.is_empty() {
        "Sin avisos de ngspice.".into()
    } else {
        format!("Avisos: {}", warnings.join(" | "))
    });
    Ok(out.join("\n"))
}

/// Guarda los resultados donde los buscan las graficas del esquema y las refresca si esta a la vista
fn show_results(source: &Source, control: &str, runs: &[(&str, results::Vectors)]) -> Answer {
    let text = read_text(&source.sch)?;
    if runs.is_empty() {
        return Err("no hay resultados".into());
    }
    // El nombre de los datos solo esta en el archivo, no en lo que envia la ventana
    let file = match &source.live {
        None => source.sch.clone(),
        Some(live) => match shown_path(live) {
            Some(p) => p,
            None if curves(&text).next().is_none() => return Ok("El esquema no tiene graficas.".into()),
            None => return Ok("Graficas sin rellenar: el esquema no se ha guardado nunca. El usuario debe guardarlo (Ctrl+S) y hay que volver a simular.".into()),
        },
    };
    let properties = read_text(&file)?;
    let name = dataset_name(&properties).ok_or("el esquema no indica un archivo de datos valido")?;
    let data = results::dataset(runs, &wanted(control, &text), &config().version);
    let target = file.with_file_name(format!("{name}.ngspice"));
    let missing: Vec<String> = curves(&text)
        .map(|c| c.split('@').next().unwrap_or(c).to_lowercase())
        .filter(|c| !c.contains(':') && !data.contains(&format!("dep {c} ")))
        .collect();
    let missing = missing.join(", ");
    if !missing.is_empty() && target.exists() {
        // Puede tener curvas calculadas por Qucs-S que aqui no se calculan
        return Ok(format!("Graficas sin actualizar: {missing} solo lo calcula Qucs-S. El usuario debe pulsar F2."));
    }
    // Se cambia de golpe, para que Qucs-S no lo lea a medias
    let tmp = file.with_file_name(format!(".{name}.tmp"));
    write_text(&tmp, &data)?;
    fs::rename(&tmp, &target).map_err(|e| {
        let _ = fs::remove_file(&tmp);
        because("No puedo guardar los datos")(e)
    })?;
    if curves(&text).next().is_none() {
        return Ok("El esquema no tiene graficas.".into());
    }
    let Some(live) = &source.live else {
        return Ok("Graficas: datos listos; se veran al abrir el esquema.".into());
    };
    // Aplicar el mismo contenido vuelve a leer los datos y conserva el historial de deshacer, al contrario que recargar
    let same = json!({"revision": live["revision"], "content": live["content"]});
    let mut out = match qucs::call("schematic.apply", same) {
        Ok(_) => "Graficas actualizadas en la ventana.".to_string(),
        Err(e) => format!("Graficas: datos listos, pero no he podido refrescar la ventana: {e}"),
    };
    if !missing.is_empty() {
        out += &format!(" Salvo {missing}: para verlo el usuario debe pulsar F2.");
    }
    Ok(out)
}

/// Curvas de ngspice que dibujan las graficas del esquema
fn curves(schematic: &str) -> impl Iterator<Item = &str> {
    schematic.lines().filter_map(|l| l.trim().strip_prefix("<\"ngspice/")?.split('"').next())
}

/// Archivo de datos que indica el esquema, solo si esta en su misma carpeta
fn dataset_name(schematic: &str) -> Option<&str> {
    let name = schematic.lines().find_map(|l| l.trim().strip_prefix("<DataSet=")?.strip_suffix('>'))?;
    let bad = |c: char| c.is_control() || "/\\:*?\"<>|".contains(c);
    (name.len() > 4 && name.ends_with(".dat") && !name.contains(bad)).then_some(name)
}

/// Senales que guardaria Qucs-S mas las que piden las graficas del esquema
fn wanted(control: &str, schematic: &str) -> HashSet<String> {
    let saved = control
        .lines()
        .map(str::trim)
        .filter(|l| l.starts_with("write ") || l.starts_with("print "))
        .flat_map(str::split_whitespace);
    let drawn = curves(schematic).map(|n| n.strip_prefix("tran.").or_else(|| n.strip_prefix("ac.")).unwrap_or(n));
    saved.chain(drawn).map(results::curve_name).filter(|n| n.ends_with(')')).collect()
}

/// Seis cifras significativas
fn brief(x: f64) -> f64 {
    format!("{x:.5e}").parse().unwrap_or(x)
}

fn measure(a: &Args) -> Answer {
    let file = a.text("file");
    let status = qucs::call("document.status", json!({})).unwrap_or_default();
    let shown = shown_path(&status);
    let asked = if file.is_empty() { None } else { Some(path(file)?) };
    let live = asked.is_none() || asked == shown;
    let dir = match &asked {
        Some(_) if !live => existing(file)?.with_extension("results"),
        _ => live_results(shown.as_deref())?,
    };
    let kind = a.get("analysis").and_then(Value::as_str).unwrap_or("tran");
    let f = dir.join(format!("{kind}.raw"));
    if !ANALYSES.contains(&kind) || !f.is_file() {
        return Err(format!("No hay resultados de {kind}. Ejecuta antes simulate."));
    }
    let revision = read_text(&dir.join(REVISION)).unwrap_or_default();
    let current = if live && !revision.is_empty() {
        qucs::call("schematic.get", json!({}))?["revision"] == json!(revision)
    } else if let Some(sch) = asked.or(shown) {
        let age = |p: &Path| fs::metadata(p).and_then(|m| m.modified()).map_err(because("No puedo leer la fecha"));
        age(&f)? >= age(&sch)? && !(live && status["changed"] == json!(true))
    } else {
        false
    };
    if !current {
        return Err("El esquema ha cambiado desde la ultima simulacion. Ejecuta simulate.".into());
    }
    let vec = results::read_raw(&f)?;
    let expr = a.text("expr");
    let r = match kind {
        "ac" => {
            let at: Vec<f64> = a.list("at").iter().filter_map(Value::as_f64).collect();
            results::measure_ac(&vec, expr, &at)?
        }
        "tran" => {
            let window = results::Window {
                start: a.number("start"),
                stop: a.number("stop"),
                fundamental: a.number("fundamental"),
                harmonics: a.get("harmonics").and_then(Value::as_i64).unwrap_or(9),
            };
            results::measure_tran(&vec, expr, &window)?
        }
        _ => json!({"value": results::evaluate(expr, &vec)?[0].0}),
    };
    Ok(r.to_string())
}

// ---------------------------------------------------------------- ventana abierta
fn as_file(content: &str, base: &str) -> String {
    let [c, w, d, p] = sections(content);
    format!(
        "<Qucs Schematic {}>\n<Properties>\n  <View=-100,-100,1500,1000,1,0,0>\n  <Grid=10,10,1>\n  \
         <DataSet={base}.dat>\n  <DataDisplay={base}.dpl>\n  <OpenDisplay=0>\n</Properties>\n<Symbol>\n</Symbol>\n\
         <Components>\n{c}</Components>\n<Wires>\n{w}</Wires>\n<Diagrams>\n{d}</Diagrams>\n<Paintings>\n{p}</Paintings>\n",
        config().version
    )
}

fn live_get() -> Result<Document, String> {
    Document::read(&qucs::call("schematic.get", json!({}))?)
}

fn describe(d: &Document) -> String {
    let changed = if d.changed { " (con cambios sin guardar)" } else { "" };
    let mut out = vec![format!("Archivo: {}{changed}", d.path.as_deref().unwrap_or("sin guardar"))];
    for c in d.components.iter().filter(|c| !c.is_ground()) {
        let kind = KINDS.iter().find(|k| k.model == c.model).map_or(c.model.as_str(), |k| k.name);
        let [l, t, r, b] = c.area;
        let pins: Vec<String> = c.pins.iter().map(|(k, q)| format!("{k}={}", d.nets[q])).collect();
        let props: Vec<String> = c.props.iter().filter(|p| p.2).map(|p| format!("{}={}", p.0, p.1)).collect();
        let mut s = format!(
            "{}{} [{kind}] centro ({},{}) caja {:?}: {}",
            if c.selected { "* " } else { "" },
            c.name,
            (l + r).div_euclid(2),
            (t + b).div_euclid(2),
            c.area,
            pins.join(", ")
        );
        if !props.is_empty() {
            s += &format!("; {}", props.join(", "));
        }
        if !c.active {
            s += "; DESACTIVADO";
        }
        out.push(s);
    }
    out.extend(d.describe_items());
    if out.len() == 1 {
        out.push("El esquema esta vacio.".into());
        return out.join("\n");
    }
    out.push(
        "* = seleccionado por el usuario. Las redes _xN no tienen nombre: refierete a ellas con @componente.pin".into(),
    );
    out.join("\n")
}

fn live_edit(a: &Args) -> Answer {
    let empty = Map::new();
    let set_props = a.get("set_props").and_then(Value::as_object).unwrap_or(&empty);
    let add = a.list("add");
    let (items, remove): (Vec<String>, Vec<String>) = a.texts("remove").into_iter().partition(|n| is_item(n));
    let clear = a.flag("clear", false);
    let (analyses, plots) = (a.list("analyses"), a.list("plots"));
    let nothing = items.is_empty() && remove.is_empty() && set_props.is_empty();
    if nothing && add.is_empty() && analyses.is_empty() && plots.is_empty() && !clear {
        return Err("No hay ningun cambio que hacer".into());
    }
    if clear && !nothing {
        return Err("clear ya lo borra todo: no se puede usar con remove ni set_props".into());
    }
    let d = live_get()?;
    let d = if clear { d.cleared() } else { d.without(&items)? };
    let e = edit(&d, add, &remove, set_props, &a.texts("label_nets"), (analyses, plots))?;
    if !e.parts.is_empty() {
        // Segunda comprobacion, con el propio Qucs-S
        let t = TempDir::new()?;
        if let Some(p) = &d.path {
            copy_siblings(Path::new(p), &t.0);
        }
        let f = t.0.join("zz_live_check.sch");
        write_text(&f, &as_file(&e.content, "live"))?;
        let bad = check(&e.parts, &netlist(&f)?);
        if !bad.is_empty() {
            let bad = bad[..bad.len().min(6)].join("; ");
            return Err(format!("Qucs-S no ve las conexiones pedidas, no he cambiado nada: {bad}"));
        }
    }
    // Lo que se anade puede quedar fuera de la vista; para lo demas no se mueve
    let added = !(add.is_empty() && analyses.is_empty() && plots.is_empty());
    let new = qucs::call("schematic.apply", json!({"revision": d.revision, "content": e.content, "showAll": added}))?;
    let hint = if added { out_of_view(&new) } else { "" };
    let new = Document::read(&new)?;
    Ok(format!("Cambio aplicado en Qucs-S, sin guardar. {}{hint}\n{}", e.notes.join(" "), describe(&new)))
}

fn live_copy(file: &str) -> Answer {
    let sch = path(file)?;
    let d = qucs::call("schematic.get", json!({}))?;
    let open = d["path"].as_str().filter(|p| !p.is_empty()).and_then(|p| canonical(Path::new(p)).ok());
    if open.as_ref() == Some(&sch) {
        return Err("Ese es el archivo del usuario; elige otro nombre para la copia".into());
    }
    backup(&sch)?;
    let base = sch.file_stem().unwrap_or_default().to_string_lossy();
    write_text(&sch, &as_file(d["content"].as_str().unwrap_or_default(), &base))?;
    Ok(format!("Copia en {}", sch.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_stay_inside() {
        let t = TempDir::new().unwrap();
        let work = t.0.join("trabajo");
        assert!(path_in(&work, "a.sch").unwrap().ends_with("a.sch"));
        fs::create_dir(work.join("sub")).unwrap();
        assert!(path_in(&work, "sub/../sub/a.sch").is_ok());
        for bad in ["../a.sch", "sub/../../a.sch", "/etc/a.sch", "a.txt", "", "..", "nada/a.sch", "a:b.sch"] {
            assert!(path_in(&work, bad).is_err(), "{bad}");
        }
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink("/tmp/fuera.sch", work.join("roto.sch")).unwrap();
            std::os::unix::fs::symlink("/etc", work.join("etc")).unwrap();
            assert!(path_in(&work, "roto.sch").is_err() && path_in(&work, "etc/a.sch").is_err());
        }
    }

    #[test]
    fn only_analyses_run() {
        let text = "tran 1e-6 1e-3\nshell rm x\nac dec 10 1 1k; shell x\n  OP\noption x\nop\ndc `x`\n";
        let got: Vec<&str> = analysis_commands(text).iter().map(|c| c.0).collect();
        assert_eq!(got, ["tran", "op"]);
    }

    #[test]
    fn names_in_use_change() {
        let mut used: HashSet<String> = ["r1", "r2", "out", "cmp"].map(String::from).into();
        let names = ["R1", "R3", "CMP", "Out", "in"].map(String::from);
        let new = rename(names.iter(), &mut used);
        assert_eq!((new.len(), &*new["R1"], &*new["CMP"], &*new["Out"]), (3, "R4", "CMP2", "Out2"));
    }

    #[test]
    fn graph_data() {
        assert_eq!(dataset_name("<Properties>\n  <DataSet=a b.dat>\n"), Some("a b.dat"));
        for bad in ["../a.dat", "a\\b.dat", "C:a.dat", ".dat", "a.sch"] {
            assert_eq!(dataset_name(&format!("<DataSet={bad}>")), None, "{bad}");
        }
        let w = wanted("write x.plot v(Out) VPr1#branch\nshell rm v(no)\n", "\t<\"ngspice/tran.i(v1)\" #0000ff 0>\n");
        let mut w: Vec<&str> = w.iter().map(String::as_str).collect();
        w.sort_unstable();
        assert_eq!(w, ["i(pr1)", "i(v1)", "v(out)"]);
    }

    #[test]
    fn descriptions_match_the_code() {
        let none = Map::new();
        for t in schemas().as_array().unwrap() {
            assert!(t["inputSchema"]["properties"].is_object());
        }
        assert!(run("create_circuit", &none).is_err_and(|e| e.contains("components")));
        assert!(list_components("").unwrap().contains("NMOS"));
    }

    #[test]
    fn limits() {
        let mut c = Command::new(if cfg!(windows) { "ping" } else { "sleep" });
        if cfg!(windows) { c.args(["-n", "20", "127.0.0.1"]) } else { c.arg("20") };
        assert!(matches!(execute(c, Duration::from_millis(200)), Err(Trouble::Timeout)));
        assert!(matches!(execute(Command::new("no-existe-esto"), Duration::from_secs(1)), Err(Trouble::Missing)));
    }
}
