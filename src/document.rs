// SPDX-License-Identifier: GPL-2.0-or-later
//! Esquema abierto en Qucs-S: leerlo y preparar una edicion.
use crate::catalog::{Point, KINDS};
use crate::circuit::*;
use regex_lite::Regex;
use serde_json::{Map, Value};
use std::collections::{BTreeSet, HashMap, HashSet};

#[derive(Clone)]
pub struct Component {
    pub name: String,
    pub model: String,
    pub active: bool,
    pub selected: bool,
    pub area: Area,
    text: Point,
    pub props: Vec<(String, String, bool)>,
    line: String,
    pub pins: Vec<(String, Point)>,
}

impl Component {
    pub fn is_ground(&self) -> bool {
        self.model == "GND"
    }

    fn read(c: &Value) -> Option<Component> {
        let text = |k: &str| c[k].as_str().map(str::to_string);
        let model = text("model")?;
        let ports: Vec<Point> = c["ports"].as_array()?.iter().map(point).collect::<Option<_>>()?;
        // Un tipo que no conocemos: pines numerados
        let names = KINDS.iter().find(|k| k.model == model && k.pins.len() == ports.len());
        let pins = ports.into_iter().enumerate();
        let pins = pins.map(|(i, p)| (names.map_or_else(|| (i + 1).to_string(), |k| k.pins[i].0.into()), p));
        let prop = |p: &Value| {
            let shown = p[2].as_bool().or_else(|| p[2].as_i64().map(|n| n != 0))?;
            Some((p[0].as_str()?.to_string(), p[1].as_str()?.to_string(), shown))
        };
        Some(Component {
            name: text("name")?,
            active: c["active"].as_bool()?,
            selected: c["selected"].as_bool()?,
            area: area(&c["box"])?,
            text: point(&c["text"])?,
            props: c["props"].as_array()?.iter().map(prop).collect::<Option<_>>()?,
            line: text("line")?,
            pins: pins.collect(),
            model,
        })
    }

    /// Como obstaculo para el cableado
    fn body(&self, nets: &HashMap<Point, String>) -> Body {
        let shown = self.props.iter().filter(|p| p.2);
        let height = 14 * (1 + shown.clone().count() as i32);
        let width = 9 * shown.map(|p| chars(&p.0) + chars(&p.1) + 1).fold(chars(&self.name), i32::max);
        Body {
            name: if self.name.is_empty() { self.model.clone() } else { self.name.clone() },
            area: self.area,
            text: self.text,
            text_size: if self.is_ground() { (0, 0) } else { (width, height) },
            pins: self.pins.iter().map(|(k, q)| (k.clone(), *q, nets[q].clone())).collect(),
        }
    }
}

fn point(v: &Value) -> Option<Point> {
    Some((v[0].as_i64()?.try_into().ok()?, v[1].as_i64()?.try_into().ok()?))
}

fn area(v: &Value) -> Option<Area> {
    let (a, b) = (point(v)?, point(&Value::from(vec![v[2].clone(), v[3].clone()]))?);
    Some([a.0, a.1, b.0, b.1])
}

#[derive(Clone, PartialEq)]
struct Wire {
    a: Point,
    b: Point,
    name: String,
    at: Point,
    offset: i32,
    init: String,
    tail: String,
}

impl Wire {
    fn plain(a: Point, b: Point) -> Wire {
        Wire { a, b, name: String::new(), at: (0, 0), offset: 0, init: String::new(), tail: String::new() }
    }

    fn line(&self) -> String {
        let label = if self.name.is_empty() {
            "\"\" 0 0 0 \"\"".to_string()
        } else {
            format!("\"{}\" {} {} {} \"{}\"", self.name, self.at.0, self.at.1, self.offset, self.init)
        };
        format!("<{} {} {} {} {label}{}>", self.a.0, self.a.1, self.b.0, self.b.1, self.tail)
    }
}

/// Conjuntos de puntos y etiquetas unidos entre si
#[derive(Default)]
struct Groups {
    ids: HashMap<Key, usize>,
    parent: Vec<usize>,
}

#[derive(PartialEq, Eq, Hash)]
enum Key {
    At(Point),
    Label(String),
}

impl Groups {
    fn find(&mut self, k: Key) -> usize {
        let next = self.parent.len();
        let mut i = *self.ids.entry(k).or_insert(next);
        if i == next {
            self.parent.push(next);
        }
        while self.parent[i] != i {
            self.parent[i] = self.parent[self.parent[i]];
            i = self.parent[i];
        }
        i
    }

    fn join(&mut self, a: Key, b: Key) {
        let (a, b) = (self.find(a), self.find(b));
        self.parent[a] = b;
    }
}

/// Nombre de la red de cada punto. Las redes sin etiqueta se llaman _x1, _x2...
fn name_nets<'a>(
    pins: impl Iterator<Item = (bool, Point)>,
    wires: impl Iterator<Item = &'a Wire> + Clone,
) -> (HashMap<Point, String>, Names) {
    let mut g = Groups::default();
    let mut points = BTreeSet::new();
    for w in wires.clone() {
        g.join(Key::At(w.a), Key::At(w.b));
        if !w.name.is_empty() {
            g.join(Key::Label(w.name.to_lowercase()), Key::At(w.a));
        }
        points.extend([w.a, w.b]);
    }
    for (ground, q) in pins {
        points.insert(q);
        if ground {
            g.join(Key::Label("gnd".into()), Key::At(q));
        }
    }
    let mut title: HashMap<usize, String> = HashMap::new();
    for w in wires.filter(|w| !w.name.is_empty()) {
        title.entry(g.find(Key::At(w.a))).or_insert_with(|| w.name.clone());
    }
    title.insert(g.find(Key::Label("gnd".into())), "gnd".into());
    let mut nets = HashMap::new();
    for q in points {
        let n = title.len();
        nets.insert(q, title.entry(g.find(Key::At(q))).or_insert_with(|| format!("_x{n}")).clone());
    }
    (nets, title.into_values().collect())
}

fn pins_of(components: &[Component]) -> impl Iterator<Item = (bool, Point)> + '_ {
    components.iter().flat_map(|c| c.pins.iter().map(|p| (c.is_ground(), p.1)))
}

#[derive(Clone)]
pub struct Document {
    pub path: Option<String>,
    pub changed: bool,
    pub revision: String,
    pub components: Vec<Component>,
    pub diagrams: Vec<Area>,
    pub nets: HashMap<Point, String>,
    wires: Vec<Wire>,
    names: Names,
    /// Graficas y dibujos, tal como vienen
    rest: [String; 2],
}

/// Las cuatro secciones del texto del esquema: componentes, cables, graficas y dibujos
pub fn sections(content: &str) -> [String; 4] {
    let mut out: [String; 4] = Default::default();
    let mut i = 0;
    for l in content.split_inclusive('\n').skip(1) {
        if l.trim_end() == "</>" {
            i += 1;
        } else if let Some(s) = out.get_mut(i) {
            s.push_str(l);
        }
    }
    out
}

/// Separa las graficas: cada una acaba en la linea </Tipo>
fn split_diagrams(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut current = String::new();
    let mut end = String::new();
    for l in text.split_inclusive('\n') {
        let t = l.trim();
        if current.is_empty() {
            if t.is_empty() {
                continue;
            }
            let kind = t.trim_start_matches('<').split(' ').next().unwrap_or_default();
            end = format!("</{kind}>");
        }
        current.push_str(l);
        if t == end {
            out.push(std::mem::take(&mut current));
        }
    }
    if !current.is_empty() {
        out.push(current);
    }
    out
}

/// Separa los dibujos y textos: uno por linea
fn split_paintings(text: &str) -> Vec<String> {
    text.split_inclusive('\n').filter(|l| !l.trim().is_empty()).map(str::to_string).collect()
}

/// Lo que se puede borrar ademas de los componentes
pub fn is_item(name: &str) -> bool {
    ["grafica:", "dibujo:", "cables:"].iter().any(|p| name.starts_with(p))
}

impl Document {
    /// Una linea por cada cosa que no es un componente, con el nombre que sirve para borrarla
    pub fn describe_items(&self) -> Vec<String> {
        let mut out = Vec::new();
        let connected = reached(&self.components, &self.wires);
        let alone = self.wires.iter().filter(|w| !connected.contains(&w.a));
        let alone: BTreeSet<&str> = alone.map(|w| self.nets[&w.a].as_str()).collect();
        if !alone.is_empty() {
            let alone: Vec<&str> = alone.into_iter().collect();
            out.push(format!("cables:sueltos (no llegan a ningun componente): {}", alone.join(", ")));
        }
        let graphs = split_diagrams(&self.rest[0]);
        for (i, a) in self.diagrams.iter().enumerate() {
            let lines = graphs.get(i).map_or("", String::as_str).lines();
            let curves: Vec<&str> =
                lines.filter_map(|l| l.trim().strip_prefix("<\"")?.split('"').next()).collect();
            out.push(format!("grafica:{} en {a:?}: {}", i + 1, curves.join(", ")));
        }
        for (i, p) in split_paintings(&self.rest[1]).iter().enumerate() {
            let short: String = p.trim().chars().take(100).collect();
            out.push(format!("dibujo:{} {short}", i + 1));
        }
        out
    }

    pub fn is_empty(&self) -> bool {
        self.components.is_empty() && self.wires.is_empty() && self.rest.iter().all(|r| r.trim().is_empty())
    }

    /// Borde derecho de todo lo dibujado y altura del primer componente
    pub fn corner(&self) -> (i32, i32) {
        let mut right: Vec<i32> = self.diagrams.iter().map(|d| d[2]).collect();
        right.extend(self.wires.iter().flat_map(|w| [w.a.0, w.b.0, w.at.0 + 9 * chars(&w.name)]));
        for c in &self.components {
            let b = c.body(&self.nets);
            right.push(b.area[2].max(b.text_area()[2]));
        }
        for p in split_paintings(&self.rest[1]) {
            let n: Vec<i32> = p.split_whitespace().skip(1).map_while(|w| w.parse().ok()).collect();
            let text = p.split('"').nth(1).map_or(0, chars);
            // <Text x y tamano ...> o <Figura x y ancho alto ...>
            right.push(match n[..] {
                [x, _, size] if p.trim().starts_with("<Text") => x + size * text,
                [x, _, width, ..] => x + width.max(0),
                _ => continue,
            });
        }
        let first = self.components.iter().filter(|c| !c.model.starts_with('.') && !c.is_ground());
        let top = first.map(|c| (c.area[1] + c.area[3]) / 2).min();
        (right.into_iter().max().unwrap_or(0), top.unwrap_or(100))
    }

    /// Nombres de componentes y de redes que ya estan en uso, en minusculas
    pub fn used_names(&self) -> (HashSet<String>, HashSet<String>) {
        let parts = self.components.iter().map(|c| c.name.to_lowercase()).collect();
        (parts, self.names.iter().map(|n| n.to_lowercase()).collect())
    }

    /// El contenido actual con lineas nuevas al final de cada seccion
    pub fn with_added(&self, added: [&[String]; 4]) -> String {
        let parts: Vec<String> = self.components.iter().map(|c| c.line.clone()).collect();
        let wires: Vec<String> = self.wires.iter().map(Wire::line).collect();
        let text = |lines: &[String]| lines.iter().map(|l| format!("{l}\n")).collect::<String>();
        let old = [text(&parts), text(&wires), self.rest[0].clone(), self.rest[1].clone()];
        let body: String = old.iter().zip(added).map(|(o, n)| format!("{o}{}</>\n", text(n))).collect();
        format!("* \n{body}")
    }

    /// El mismo documento sin nada dentro
    pub fn cleared(mut self) -> Document {
        self.components.clear();
        self.diagrams.clear();
        self.wires.clear();
        self.rest = Default::default();
        self.rename_nets();
        self
    }

    /// Quita graficas, dibujos y cables sueltos
    pub fn without(mut self, items: &[String]) -> Result<Document, String> {
        let mut graphs = split_diagrams(&self.rest[0]);
        let mut paintings = split_paintings(&self.rest[1]);
        if graphs.len() != self.diagrams.len() {
            return Err("No entiendo las graficas del esquema; no he cambiado nada".into());
        }
        let (mut no_graphs, mut no_paintings) = (BTreeSet::new(), BTreeSet::new());
        for item in items {
            let (kind, which) = item.split_once(':').unwrap_or((item.as_str(), ""));
            if kind == "cables" {
                if which != "sueltos" {
                    return Err(format!("No existe {item}. Solo se pueden borrar cables:sueltos"));
                }
                let connected = reached(&self.components, &self.wires);
                self.wires.retain(|w| connected.contains(&w.a));
                drop_lone_grounds(&mut self.components, &self.wires);
                continue;
            }
            let (total, gone) = match kind {
                "grafica" => (graphs.len(), &mut no_graphs),
                "dibujo" => (paintings.len(), &mut no_paintings),
                _ => return Err(format!("No existe {item}")),
            };
            match which.parse::<usize>() {
                Ok(i) if (1..=total).contains(&i) => gone.insert(i - 1),
                _ => return Err(format!("No existe {item}. Hay {total}, numeradas desde 1")),
            };
        }
        // De atras adelante, para que los numeros sigan valiendo
        for i in no_graphs.into_iter().rev() {
            graphs.remove(i);
            self.diagrams.remove(i);
        }
        for i in no_paintings.into_iter().rev() {
            paintings.remove(i);
        }
        self.rest = [graphs.concat(), paintings.concat()];
        self.rename_nets();
        Ok(self)
    }

    fn rename_nets(&mut self) {
        let (nets, names) = name_nets(pins_of(&self.components), self.wires.iter());
        self.nets = nets;
        self.names = names;
    }

    pub fn read(d: &Value) -> Result<Document, String> {
        const BAD: &str = "No entiendo lo que ha enviado Qucs-S";
        let list = |k: &str| d[k].as_array().ok_or(BAD);
        let components =
            list("components")?.iter().map(Component::read).collect::<Option<Vec<_>>>().ok_or(BAD)?;
        let diagrams = list("diagrams")?.iter().map(area).collect::<Option<Vec<_>>>().ok_or(BAD)?;
        let [_, wires, rest @ ..] = sections(d["content"].as_str().ok_or(BAD)?);
        let format =
            Regex::new(r#"^<(-?\d+) (-?\d+) (-?\d+) (-?\d+) "([^"]*)" (-?\d+) (-?\d+) (-?\d+) "([^"]*)"(.*)>$"#);
        let format = format.unwrap();
        let wire = |l: &str| {
            let m = format.captures(l.trim())?;
            let n = |i: usize| m[i].parse().ok();
            Some(Wire {
                a: (n(1)?, n(2)?),
                b: (n(3)?, n(4)?),
                name: m[5].into(),
                at: (n(6)?, n(7)?),
                offset: n(8)?,
                init: m[9].into(),
                tail: m[10].into(),
            })
        };
        let wires = wires
            .lines()
            .filter(|l| !l.trim().is_empty())
            .map(|l| wire(l).ok_or_else(|| format!("No entiendo este cable: {l}")))
            .collect::<Result<Vec<_>, _>>()?;
        let (nets, names) = name_nets(pins_of(&components), wires.iter());
        Ok(Document {
            path: d["path"].as_str().filter(|p| !p.is_empty()).map(str::to_string),
            changed: d["changed"].as_bool().unwrap_or(true),
            revision: d["revision"].as_str().ok_or(BAD)?.into(),
            components,
            diagrams,
            nets,
            wires,
            names,
            rest,
        })
    }

    fn component(&self, name: &str) -> Result<&Component, String> {
        self.components.iter().rfind(|c| !c.is_ground() && c.name == name).ok_or_else(|| {
            let all: Vec<&str> = self.components.iter().filter(|c| !c.is_ground()).map(|c| c.name.as_str()).collect();
            format!("No existe el componente {name}. Hay: {}", all.join(", "))
        })
    }

    /// "@R1.2" es la red de ese pin; lo demas, el nombre de una red
    fn resolve(&self, text: &str) -> Result<String, String> {
        let Some(pin) = text.strip_prefix('@') else {
            if text.eq_ignore_ascii_case("gnd") {
                return Ok("gnd".into());
            }
            let known = self.names.iter().find(|x| x.to_lowercase() == text.to_lowercase());
            return Ok(known.cloned().unwrap_or_else(|| text.into()));
        };
        let (name, k) = pin.split_once('.').unwrap_or((pin, ""));
        let c = self.component(name)?;
        let found = c.pins.iter().find(|p| p.0 == k).map(|p| self.nets[&p.1].clone());
        found.ok_or_else(|| {
            let all: Vec<&str> = c.pins.iter().map(|p| p.0.as_str()).collect();
            format!("No existe el pin {pin}. Pines de {name}: {}", all.join(", "))
        })
    }
}

/// Cambia valores dentro de la linea de un componente, sin tocar nada mas
fn set_properties(c: &mut Component, new: &Map<String, Value>) -> Result<(), String> {
    let name = &c.name;
    let b = c.line.as_bytes();
    let (mut spans, mut from) = (Vec::new(), c.line.find('"'));
    while let Some(i) = from {
        let Some(j) = c.line[i + 1..].find('"').map(|j| i + 1 + j) else { break };
        let value = b.get(j + 1) == Some(&b' ')
            && matches!(b.get(j + 2), Some(b'0' | b'1'))
            && matches!(b.get(j + 3), Some(b' ' | b'>'));
        if value {
            spans.push(i + 1..j);
            from = c.line[j + 1..].find('"').map(|k| j + 1 + k);
        } else {
            from = Some(j);
        }
    }
    if spans.len() != c.props.len() {
        return Err(format!("{name}: no puedo editar sus propiedades con seguridad"));
    }
    let mut edits: Vec<(usize, String)> = Vec::new();
    for (k, v) in new {
        let Some(i) = c.props.iter().position(|p| p.0.to_lowercase() == k.to_lowercase()) else {
            let all: Vec<&str> = c.props.iter().map(|p| p.0.as_str()).collect();
            return Err(format!("{name}: propiedad desconocida {k}. Validas: {}", all.join(", ")));
        };
        let v = as_text(v);
        if unsafe_text(&v) || edits.iter().any(|e| e.0 == i) {
            return Err(format!("{name}: valor no valido en {k}"));
        }
        edits.push((i, v));
    }
    // De atras adelante, para que las posiciones sigan valiendo
    edits.sort_by_key(|e| std::cmp::Reverse(e.0));
    for (i, v) in edits {
        c.line.replace_range(spans[i].clone(), &v);
    }
    Ok(())
}

/// Puntos de los cables que llegan, por cable, a algun componente. Las masas no cuentan.
fn reached(components: &[Component], wires: &[Wire]) -> HashSet<Point> {
    let mut g = Groups::default();
    for w in wires {
        g.join(Key::At(w.a), Key::At(w.b));
    }
    let pins: Vec<Point> = pins_of(components).filter(|p| !p.0).map(|p| p.1).collect();
    let live: HashSet<usize> = pins.into_iter().map(|q| g.find(Key::At(q))).collect();
    let mut out = HashSet::new();
    for w in wires {
        if live.contains(&g.find(Key::At(w.a))) {
            out.extend([w.a, w.b]);
        }
    }
    out
}

/// Quita las masas que no tocan ningun cable ni componente
fn drop_lone_grounds(components: &mut Vec<Component>, wires: &[Wire]) {
    let mut used: HashSet<Point> = wires.iter().flat_map(|w| [w.a, w.b]).collect();
    used.extend(pins_of(components).filter(|p| !p.0).map(|p| p.1));
    components.retain(|c| !c.is_ground() || c.pins.iter().any(|p| used.contains(&p.1)));
}

/// Extremos de cable sin etiqueta a los que no llega nada mas
fn loose(components: &[Component], wires: &[Wire]) -> HashSet<Point> {
    let mut used: HashMap<Point, u32> = HashMap::new();
    for (_, q) in pins_of(components) {
        *used.entry(q).or_default() += 1;
    }
    for w in wires {
        *used.entry(w.a).or_default() += 1;
        if w.b != w.a {
            *used.entry(w.b).or_default() += 1;
        }
    }
    let open = wires.iter().filter(|w| w.a != w.b && w.name.is_empty());
    open.flat_map(|w| [w.a, w.b]).filter(|q| used[q] == 1).collect()
}

fn on_grid(q: Point) -> bool {
    q.0 % G == 0 && q.1 % G == 0
}

pub struct Edit {
    pub content: String,
    pub parts: Vec<Part>,
    pub notes: Vec<String>,
}

/// Prepara el contenido nuevo del esquema. No cambia nada por si misma.
pub fn edit(
    doc: &Document,
    add: &[Value],
    remove: &[String],
    set_props: &Map<String, Value>,
    label_nets: &[String],
    (analyses, plots): (&[Value], &[Value]),
) -> Result<Edit, String> {
    for n in remove.iter().chain(set_props.keys()) {
        doc.component(n)?;
    }
    let mut components = doc.components.clone();
    for (n, new) in set_props {
        let new = new.as_object().ok_or_else(|| format!("set_props: {n} debe ser un objeto"))?;
        let c = components.iter_mut().rfind(|c| !c.is_ground() && c.name == *n).unwrap();
        set_properties(c, new)?;
    }
    components.retain(|c| c.is_ground() || !remove.contains(&c.name));
    let mut wires = doc.wires.clone();
    if !remove.is_empty() && add.is_empty() {
        remove_loose(doc, &mut components, &mut wires);
    }

    let mut out = Edit { content: String::new(), parts: Vec::new(), notes: Vec::new() };
    let mut grounds = Vec::new();
    if !add.is_empty() {
        grounds = insert(doc, add, label_nets, &components, &mut wires, &mut out)?;
    }

    let extras = add_extras(doc, &components, &out.parts, analyses, plots)?;

    let mut lines = vec!["* ".to_string()];
    lines.extend(components.iter().map(|c| c.line.clone()));
    lines.extend(grounds.iter().map(ground_line));
    lines.extend(out.parts.iter().map(Part::line));
    lines.extend(extras.analyses);
    lines.push("</>".into());
    lines.extend(wires.iter().map(Wire::line));
    lines.push("</>\n".into());
    let diagrams: String = extras.diagrams.iter().map(|l| format!("{l}\n")).collect();
    out.content = format!("{}{}{diagrams}</>\n{}</>\n", lines.join("\n"), doc.rest[0], doc.rest[1]);

    // Lo que ya habia sigue conectado igual y lo nuevo va donde se pidio
    let new_pins = out.parts.iter().flat_map(|p| &p.body.pins);
    let all = pins_of(&components)
        .chain(grounds.iter().map(|g| (true, g.0)))
        .chain(new_pins.map(|p| (false, p.1)));
    let (nets, _) = name_nets(all, wires.iter());
    let mut pairs = Pairing::default();
    let old = components.iter().filter(|c| !c.is_ground());
    let old = old.flat_map(|c| c.pins.iter().map(move |(k, q)| (&doc.nets[q], q, &c.name, k)));
    let new = out.parts.iter().flat_map(|p| p.body.pins.iter().map(move |(k, q, n)| (n, q, &p.body.name, k)));
    for (want, q, name, k) in old.chain(new) {
        if !pairs.matches(want, &nets[q]) {
            return Err(format!("La edicion alteraria las conexiones en {name}.{k}; no he cambiado nada"));
        }
    }
    Ok(out)
}

/// Simulaciones y graficas nuevas, debajo de todo lo que hay
fn add_extras(
    doc: &Document,
    components: &[Component],
    parts: &[Part],
    analyses: &[Value],
    plots: &[Value],
) -> Result<Extras, String> {
    let mut kinds: Vec<(&str, &str)> = components.iter().map(|c| (c.model.as_str(), c.name.as_str())).collect();
    for a in analyses {
        let model = match a["type"].as_str() {
            Some("tran") => ".TR",
            Some("ac") => ".AC",
            _ => ".DC",
        };
        if let Some((_, name)) = kinds.iter().find(|k| k.0 == model) {
            return Err(format!("Ya hay una simulacion de ese tipo ({name}): cambiala con set_props"));
        }
        kinds.push((model, "repetida en analyses"));
    }
    let olds: Vec<Body> = components.iter().map(|c| c.body(&doc.nets)).collect();
    let bodies = || olds.iter().chain(parts.iter().map(|p| &p.body));
    let left = bodies().map(|b| b.area[0]).chain(doc.diagrams.iter().map(|d| d[0])).min().unwrap_or(100);
    let low = bodies().map(|b| b.area[3].max(b.text_area()[3])).chain(doc.diagrams.iter().map(|d| d[3] + 40));
    let low = low.max().unwrap_or(100);
    // Ningun nombre nuevo coincide con uno que acabe en un numero ya usado
    let number = |n: &str| n.trim_start_matches(|c: char| !c.is_ascii_digit()).parse::<usize>().ok();
    let used = components.iter().filter(|c| c.model.starts_with('.')).filter_map(|c| number(&c.name));
    let first = used.filter(|n| *n < 10_000).max().unwrap_or(0);
    extras(analyses, plots, first, (floor(left) + G, floor(low + 70)))
}

/// Quita los cables y las masas que se quedan colgando al borrar componentes
fn remove_loose(doc: &Document, components: &mut Vec<Component>, wires: &mut Vec<Wire>) {
    let old = loose(&doc.components, &doc.wires);
    loop {
        let now = loose(components, wires);
        let before = wires.len();
        let bad = |q: &Point| now.contains(q) && !old.contains(q);
        wires.retain(|w| !w.name.is_empty() || !(bad(&w.a) || bad(&w.b)));
        if wires.len() == before {
            break;
        }
    }
    // Con etiqueta o sin ella, sobra el cable que tenia componentes y ya no tiene ninguno
    let (had, has) = (reached(&doc.components, &doc.wires), reached(components, wires));
    wires.retain(|w| !had.contains(&w.a) || has.contains(&w.a));
    drop_lone_grounds(components, wires);
}

/// Coloca y cablea los componentes nuevos. Devuelve las masas que ha puesto.
fn insert(
    doc: &Document,
    add: &[Value],
    label_nets: &[String],
    components: &[Component],
    wires: &mut Vec<Wire>,
    out: &mut Edit,
) -> Result<Vec<(Point, i32)>, String> {
    let mut taken: HashSet<String> = components.iter().map(|c| c.name.to_lowercase()).collect();
    for d in add {
        let mut d = d.as_object().ok_or("Cada componente debe ser un objeto")?.clone();
        if let Some(Value::Object(pins)) = d.get_mut("pins") {
            for net in pins.values_mut() {
                *net = Value::from(doc.resolve(&as_text(net))?);
            }
        }
        let p = Part::new(&d)?;
        if !taken.insert(p.body.name.to_lowercase()) {
            return Err(format!("Ya existe {}", p.body.name));
        }
        out.parts.push(p);
    }
    let parts = &out.parts;
    let olds: Vec<Body> = components.iter().map(|c| c.body(&doc.nets)).collect();
    for (i, p) in parts.iter().enumerate() {
        let others = olds.iter().chain(parts[i + 1..].iter().map(|q| &q.body)).map(|b| (b.name.as_str(), &b.area));
        let mut others = others.chain(doc.diagrams.iter().map(|d| ("una grafica", d)));
        if let Some((n, _)) = others.find(|(_, b)| overlap(&p.body.area, b)) {
            return Err(format!("{} se solapa con {n}; elige otra posicion", p.body.name));
        }
    }

    let bodies = || olds.iter().chain(parts.iter().map(|p| &p.body));
    let mut r = Router::new(bodies())?;
    for w in wires.iter() {
        let (a, b, net) = (w.a, w.b, &doc.nets[&w.a]);
        r.fixed.extend([a, b]);
        if a == b {
            continue;
        }
        if !on_grid(a) || !on_grid(b) {
            r.obstacle([floor(a.0), floor(a.1), b.0 + G - 1, b.1 + G - 1]);
            continue;
        }
        let step = ((b.0 - a.0).signum() * G, (b.1 - a.1).signum() * G);
        let count = (b.0 - a.0).abs().max((b.1 - a.1).abs()) / G;
        let path: Vec<Point> = (0..=count).map(|i| (a.0 + step.0 * i, a.1 + step.1 * i)).collect();
        for q in &path {
            let mut here = parts.iter().flat_map(|p| &p.body.pins).filter(|p| p.1 == *q);
            if here.any(|p| p.2 != *net) {
                return Err(format!("Un pin nuevo cae sobre un cable de otra red en {q:?}; elige otra posicion"));
            }
            let inside = |b: &Area| b[0] < q.0 && q.0 < b[2] && b[1] < q.1 && q.1 < b[3];
            if parts.iter().any(|p| inside(&p.body.area)) {
                return Err(format!("Un componente nuevo tapa un cable en {q:?}; elige otra posicion"));
            }
        }
        r.add(net, &path);
    }
    for d in &doc.diagrams {
        r.obstacle([floor(d[0]), floor(d[1]), d[2], d[3]]);
    }
    for q in r.owner.keys() {
        let l = &mut r.lim;
        *l = [l[0].min(q.0 - 200), l[1].min(q.1 - 200), l[2].max(q.0 + 200), l[3].max(q.1 + 200)];
    }
    r.lim = [floor(r.lim[0]), floor(r.lim[1]), r.lim[2], r.lim[3]];
    let old_edges = r.edges.clone();
    let had = |n: &str, q: &Point| old_edges.get(n).and_then(|e| e.get(q));

    let mut nets = collect_nets(parts);
    let mut known = HashMap::new();
    for n in nets.keys().filter(|n| *n != "gnd" && doc.names.contains(*n)) {
        let mut start: HashSet<Point> = r.edges.get(n).into_iter().flat_map(|e| e.keys().copied()).collect();
        start.extend(doc.nets.iter().filter(|(q, m)| *m == n && on_grid(**q)).map(|x| *x.0));
        if start.is_empty() {
            return Err(format!("No puedo llegar a la red {n}: esta fuera de la rejilla"));
        }
        known.insert(n.clone(), start);
    }
    for n in label_nets {
        if !nets.contains_key(n) || n.starts_with('_') {
            return Err(format!("label_nets: {n} no es una red con nombre de los componentes nuevos"));
        }
    }
    let made = connect(&mut r, &mut nets, label_nets, &mut out.notes, &known)?;

    // Los cables existentes se parten donde nace una rama nueva
    let mut cut: Vec<Wire> = Vec::new();
    for w in wires.iter() {
        let (a, b, n) = (w.a, w.b, &doc.nets[&w.a]);
        if a == b {
            if !cut.contains(w) {
                cut.push(w.clone());
            }
            continue;
        }
        let between = |q: &Point| {
            a.0 == b.0 && q.0 == a.0 && a.1 < q.1 && q.1 < b.1 || a.1 == b.1 && q.1 == a.1 && a.0 < q.0 && q.0 < b.0
        };
        let mut ends = vec![a, b];
        if on_grid(a) && on_grid(b) {
            let e = r.edges.get(n).into_iter().flatten();
            ends.extend(e.filter(|(q, v)| between(q) && Some(*v) != had(n, q)).map(|x| *x.0));
            ends.sort_unstable();
            if a > b {
                ends.reverse();
            }
        }
        r.fixed.extend(&ends);
        let mut at = 0;
        for (i, e) in ends.windows(2).enumerate() {
            let size = (e[0].0 - e[1].0).abs() + (e[0].1 - e[1].1).abs();
            let mut piece = Wire { a: e[0], b: e[1], ..w.clone() };
            if !w.name.is_empty() && at <= w.offset && (w.offset < at + size || i == ends.len() - 2) {
                piece.offset -= at;
            } else {
                piece.name.clear();
                piece.init.clear();
            }
            cut.push(piece);
            at += size;
        }
    }
    *wires = cut;

    let mut busy: Vec<Area> = bodies().map(|b| b.area).collect();
    busy.extend(bodies().map(Body::text_area));
    let labelled = wires.iter().filter(|w| !w.name.is_empty());
    busy.extend(labelled.map(|w| [w.at.0, w.at.1, w.at.0 + 9 * chars(&w.name), w.at.1 + 18]));
    let mut placer = Placer::new(&r, busy);
    for n in r.edges.keys() {
        let mut segs = r.segments(n);
        segs.retain(|(p, q)| {
            let next = (p.0 + G * (q.0 - p.0).signum(), p.1 + G * (q.1 - p.1).signum());
            !had(n, p).is_some_and(|e| e.contains(&next))
        });
        let mut want: Vec<Segment> =
            segs.iter().copied().filter(|s| made.labels.contains(&(n.clone(), *s))).collect();
        if want.is_empty() && n != "gnd" && !n.starts_with('_') && !doc.names.contains(n) {
            want.extend(main_segment(&segs));
        }
        for s in segs {
            let mut w = Wire::plain(s.0, s.1);
            if want.contains(&s) {
                let l = placer.place(n, &[s]);
                (w.at, w.offset, w.name) = ((l.x, l.y), l.offset, n.clone());
            }
            wires.push(w);
        }
    }
    Ok(made.grounds)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const GRAPHS: &str = "<Rect 0 400 100 50 3 \"\" \"\" \"\">\n\t<\"ngspice/ac.v(out)\" #0000ff 0>\n  </Rect>\n\
                          <Tab 200 400 100 50 3 \"\" \"\" \"\">\n\t<\"ngspice/v(in)\" #0000ff 0>\n  </Tab>\n";

    /// R1 entre in y out; C1 entre out y masa
    fn sample() -> Document {
        let part = |name: &str, model: &str, x: i32, ports: Value| {
            json!({"name": name, "model": model, "active": true, "selected": false, "text": [x, 120],
                   "box": [x - 30, 90, x + 30, 110], "ports": ports, "props": [], "line": format!("<{model} {name}>")})
        };
        let wires = "<100 100 170 100 \"in\" 110 70 20 \"\">\n<230 100 370 100 \"out\" 240 70 20 \"\">\n\
                     <430 100 500 100 \"\" 0 0 0 \"\">\n";
        let text = "<Text 0 0 16 #000000 0 \"Titulo\">\n";
        Document::read(&json!({
            "path": "", "changed": false, "revision": "r", "diagrams": [[0, 350, 100, 400], [200, 350, 300, 400]],
            "components": [
                part("R1", "R", 200, json!([[170, 100], [230, 100]])),
                part("C1", "C", 400, json!([[370, 100], [430, 100]])),
                part("*", "GND", 500, json!([[500, 100]]))],
            "content": format!("* \n<R R1>\n<C C1>\n<GND *>\n</>\n{wires}</>\n{GRAPHS}</>\n{text}</>\n"),
        }))
        .unwrap()
    }

    fn remove(doc: &Document, names: &[&str]) -> [String; 4] {
        let names: Vec<String> = names.iter().map(|n| n.to_string()).collect();
        sections(&edit(doc, &[], &names, &Map::new(), &[], (&[], &[])).unwrap().content)
    }

    #[test]
    fn labelled_wires_go_with_their_last_component() {
        let [parts, wires, ..] = remove(&sample(), &["R1"]);
        assert!(!wires.contains("\"in\"") && wires.contains("\"out\""), "{wires}");
        assert!(parts.contains("GND"), "{parts}");
        let [parts, wires, graphs, texts] = remove(&sample(), &["R1", "C1"]);
        assert_eq!((parts.as_str(), wires.as_str()), ("", ""));
        assert!(graphs == GRAPHS && texts.contains("Titulo"));
    }

    #[test]
    fn everything_can_go() {
        let d = sample().cleared();
        assert!(d.describe_items().is_empty() && d.is_empty() && !sample().is_empty());
        assert_eq!(edit(&d, &[], &[], &Map::new(), &[], (&[], &[])).unwrap().content, "* \n</>\n</>\n</>\n</>\n");
    }

    #[test]
    fn analyses_and_plots_go_below() {
        let plots = [json!({"analysis": "tran", "vectors": ["v(out)"]})];
        let add = |a: &[Value]| edit(&sample(), &[], &[], &Map::new(), &[], (a, &plots));
        let [parts, _, graphs, _] = sections(&add(&[json!({"type": "tran", "Stop": "1 ms"})]).unwrap().content);
        assert!(parts.contains("<.TR TR1 1 ") && graphs.starts_with(GRAPHS), "{parts}");
        let added = split_diagrams(&graphs);
        assert_eq!(added.len(), 3);
        let top = added[2].split(' ').nth(2).unwrap().parse::<i32>().unwrap() - 220;
        assert!(top > 400, "{top}");
        assert!(add(&[json!({"type": "ac"}), json!({"type": "ac"})]).is_err());
    }

    #[test]
    fn single_items() {
        let items = |v: &[&str]| v.iter().map(|n| n.to_string()).collect::<Vec<_>>();
        let d = sample().without(&items(&["grafica:1", "dibujo:1", "cables:sueltos"])).unwrap();
        assert!(d.rest[0].starts_with("<Tab") && d.rest[1].is_empty());
        assert_eq!((d.diagrams.len(), d.wires.len(), d.components.len()), (1, 3, 3));
        for bad in ["grafica:0", "grafica:3", "dibujo:x", "cables:in"] {
            assert!(sample().without(&items(&[bad])).is_err(), "{bad}");
        }
    }
}
