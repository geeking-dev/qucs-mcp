// SPDX-License-Identifier: GPL-2.0-or-later
//! Geometria del esquema: colocar, cablear y comprobar conexiones.
use crate::catalog::{self, Kind, Point};
use indexmap::{IndexMap, IndexSet};
use regex_lite::Regex;
use serde_json::{Map, Value};
use std::cmp::Reverse;
use std::collections::{BTreeSet, BinaryHeap, HashMap, HashSet};

/// Rejilla de Qucs-S
pub const G: i32 = 10;
/// Propiedades visibles como maximo por componente
const SHOWN: usize = 4;
const SOURCES: &[&str] = &["Vdc", "Vac", "Vrect", "Vpulse", "Idc"];
/// Limite de coordenadas: evita recorrer rejillas enormes
const LIMIT: f64 = 20_000.0;

pub type Area = [i32; 4];
pub type Segment = (Point, Point);
type Edges = IndexMap<String, HashMap<Point, BTreeSet<Point>>>;
/// Red -> pines: posicion, direccion de salida y nombre para los mensajes
pub type Nets = IndexMap<String, Vec<(Point, Point, String)>>;

pub fn floor(v: i32) -> i32 {
    v.div_euclid(G) * G
}

fn ceil(v: i32) -> i32 {
    -floor(-v)
}

fn nearest(v: f64) -> i32 {
    (v / G as f64).round_ties_even() as i32 * G
}

fn length(s: &Segment) -> i32 {
    (s.0 .0 - s.1 .0).abs() + (s.0 .1 - s.1 .1).abs()
}

pub fn overlap(a: &Area, b: &Area) -> bool {
    a[0] < b[2] && b[0] < a[2] && a[1] < b[3] && b[1] < a[3]
}

pub fn chars(s: &str) -> i32 {
    s.chars().count() as i32
}

/// Ni un valor ni un titulo pueden romper el formato del archivo
pub fn unsafe_text(s: &str) -> bool {
    s.contains(['"', '<', '>', '\n', '\r'])
}

/// Claude manda a veces un numero donde se espera un texto
pub fn as_text(v: &Value) -> String {
    v.as_str().map_or_else(|| v.to_string(), str::to_string)
}

fn valid_name(s: &str, underscore_first: bool) -> bool {
    let mut c = s.chars();
    c.next().is_some_and(|c| c.is_ascii_alphabetic() || underscore_first && c == '_')
        && c.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

fn turn(p: Point, rot: i32, mirror: bool) -> Point {
    let (mut x, mut y) = if mirror { (p.0, -p.1) } else { p };
    for _ in 0..rot {
        (x, y) = (y, -x);
    }
    (x, y)
}

/// Lo que el cableado necesita saber de un componente, nuevo o ya dibujado
pub struct Body {
    pub name: String,
    pub area: Area,
    pub text: Point,
    pub text_size: Point,
    /// Pin -> posicion y red
    pub pins: Vec<(String, Point, String)>,
}

impl Body {
    pub fn text_area(&self) -> Area {
        let (x, y) = self.text;
        [x, y, x + self.text_size.0, y + self.text_size.1]
    }
}

pub struct Part {
    pub kind: &'static Kind,
    pub body: Body,
    out: Vec<Point>,
    at: Point,
    rot: i32,
    mirror: bool,
    props: Vec<(&'static str, String, bool)>,
}

impl Part {
    pub fn new(d: &Map<String, Value>) -> Result<Part, String> {
        let text = |k: &str| d.get(k).and_then(Value::as_str).ok_or(format!("Falta el campo \"{k}\" en un componente"));
        let name = text("name")?.to_string();
        let type_name = text("type")?;
        let kind = catalog::kind(type_name)
            .ok_or_else(|| format!("{name}: tipo desconocido {type_name}. Usa list_components."))?;
        if !valid_name(&name, false) {
            return Err(format!("Nombre no valido: {name:?}"));
        }
        let source = SOURCES.contains(&kind.name);
        let rot = match d.get("rot") {
            None | Some(Value::Null) => i64::from(source),
            Some(v) => v.as_i64().ok_or(format!("{name}: rot debe ser un entero"))?,
        }
        .rem_euclid(4) as i32;
        let mirror = match d.get("mirror") {
            None | Some(Value::Null) => false,
            Some(v) => v.as_bool().ok_or(format!("{name}: mirror debe ser true o false"))?,
        };
        if mirror && source {
            return Err(format!("{name}: las fuentes no admiten mirror; usa rot"));
        }
        let at: Vec<f64> =
            d.get("at").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_f64).collect();
        let [x, y] = at[..] else { return Err(format!("{name}: at debe ser [x, y]")) };
        if x.abs() > LIMIT || y.abs() > LIMIT {
            return Err(format!("{name}: la posicion esta demasiado lejos"));
        }
        let (x, y) = (nearest(x), nearest(y));

        let given = d.get("pins").and_then(Value::as_object).ok_or(format!("{name}: falta el campo \"pins\""))?;
        if given.len() != kind.pins.len() || !kind.pins.iter().all(|p| given.contains_key(p.0)) {
            let mut all: Vec<&str> = kind.pins.iter().map(|p| p.0).collect();
            all.sort_unstable();
            return Err(format!("{name}: hay que conectar exactamente los pines {}", all.join(", ")));
        }
        let (mut pins, mut out) = (Vec::new(), Vec::new());
        // En el orden en que llegan: de el depende el orden de cableado
        for (k, net) in given {
            let net = as_text(net);
            if !valid_name(&net, true) {
                return Err(format!("{name}: nombre de red no valido {net:?}"));
            }
            let p = kind.pins.iter().find(|p| p.0 == k).unwrap().1;
            let q = turn(p, rot, mirror);
            let o = if kind.name != "Switch" && p.0.abs() >= 30 {
                (if p.0 < 0 { -1 } else { 1 }, 0)
            } else {
                (0, if p.1 < 0 { -1 } else { 1 })
            };
            pins.push((k.clone(), (x + q.0, y + q.1), net));
            out.push(turn(o, rot, mirror));
        }

        let none = Map::new();
        let user = match d.get("props") {
            None | Some(Value::Null) => &none,
            Some(v) => v.as_object().ok_or(format!("{name}: props debe ser un objeto"))?,
        };
        let mut props: Vec<(&str, String, bool)> =
            catalog::properties(kind.model).iter().map(|p| (p.0, p.1.to_string(), false)).collect();
        for (k, v) in kind.fixed {
            if let Some(p) = props.iter_mut().find(|p| p.0 == *k) {
                p.1 = v.to_string();
            }
        }
        for (i, (k, v)) in user.iter().enumerate() {
            let v = as_text(v);
            if unsafe_text(&v) {
                return Err(format!("{name}: valor no valido en {k}"));
            }
            let Some(p) = props.iter_mut().find(|p| p.0.eq_ignore_ascii_case(k)) else {
                let all: Vec<&str> = props.iter().map(|p| p.0).collect();
                return Err(format!("{name}: propiedad desconocida {k}. Validas: {}", all.join(", ")));
            };
            p.1 = v;
            p.2 |= i < SHOWN;
        }

        let [l, t, r, b] = kind.area;
        let (p, q) = (turn((l, t), rot, mirror), turn((r, b), rot, mirror));
        let area = [x + p.0.min(q.0), y + p.1.min(q.1), x + p.0.max(q.0), y + p.1.max(q.1)];
        let shown = props.iter().filter(|p| p.2);
        let height = 14 * (1 + shown.clone().count() as i32);
        let width = 9 * shown.map(|p| chars(p.0) + chars(&p.1) + 1).fold(chars(&name), i32::max);
        let flat = area[2] - area[0] > area[3] - area[1] && pins.len() == 2;
        let text = if flat || ["OpAmp", "VCVS", "VCCS"].contains(&kind.name) {
            (area[0] + 4, area[3] + 4)
        } else {
            (area[2] + 6, y - height / 2)
        };
        let body = Body { name, area, text, text_size: (width, height), pins };
        Ok(Part { kind, body, out, at: (x, y), rot, mirror, props })
    }

    /// Linea del archivo .sch
    pub fn line(&self) -> String {
        let (x, y) = self.at;
        let (tx, ty) = self.body.text;
        let mut s = format!(
            "<{} {} 1 {x} {y} {} {} {} {}",
            self.kind.model, self.body.name, tx - x, ty - y, i32::from(self.mirror), self.rot
        );
        for (_, v, d) in &self.props {
            s += &format!(" \"{v}\" {}", i32::from(*d));
        }
        s + ">"
    }

    pub fn net(&self, pin: &str) -> &str {
        self.body.pins.iter().find(|p| p.0 == pin).map_or("", |p| &p.2)
    }
}

pub fn collect_nets(parts: &[Part]) -> Nets {
    let mut nets = Nets::new();
    for p in parts {
        for ((k, pos, net), out) in p.body.pins.iter().zip(&p.out) {
            nets.entry(net.clone()).or_default().push((*pos, *out, format!("{}.{k}", p.body.name)));
        }
    }
    nets
}

/// Cableado ortogonal con A*. Los cruces solo se permiten en angulo recto y sin nodo.
pub struct Router {
    pub block: HashSet<Point>,
    soft: HashSet<Point>,
    pin: HashMap<Point, String>,
    pub edges: Edges,
    pub owner: HashMap<Point, BTreeSet<String>>,
    /// Extremos de cables que ya existian
    pub fixed: HashSet<Point>,
    pub lim: Area,
}

impl Router {
    pub fn new<'a>(bodies: impl Iterator<Item = &'a Body>) -> Result<Router, String> {
        let mut r = Router {
            block: HashSet::new(),
            soft: HashSet::new(),
            pin: HashMap::new(),
            edges: Edges::new(),
            owner: HashMap::new(),
            fixed: HashSet::new(),
            lim: [i32::MAX, i32::MAX, i32::MIN, i32::MIN],
        };
        for p in bodies {
            let [x0, y0, x1, y1] = p.area;
            r.obstacle([ceil(x0), ceil(y0), x1, y1]);
            let [tx, ty, tr, tb] = p.text_area();
            for x in (floor(tx)..=tr).step_by(G as usize) {
                r.soft.extend((floor(ty)..=tb).step_by(G as usize).map(|y| (x, y)));
            }
            for (k, q, net) in &p.pins {
                if r.pin.get(q).is_some_and(|n| n != net) {
                    return Err(format!("{}: el pin {k} coincide con un pin de otra red en {q:?}", p.name));
                }
                r.pin.insert(*q, net.clone());
            }
            r.lim = [r.lim[0].min(x0), r.lim[1].min(y0), r.lim[2].max(x1), r.lim[3].max(y1)];
        }
        r.lim = [r.lim[0] - 200, r.lim[1] - 200, r.lim[2] + 200, r.lim[3] + 200];
        Ok(r)
    }

    /// Bloquea los puntos de la rejilla de una zona
    pub fn obstacle(&mut self, [x0, y0, x1, y1]: Area) {
        for x in (x0..=x1).step_by(G as usize) {
            self.block.extend((y0..=y1).step_by(G as usize).map(|y| (x, y)));
        }
    }

    pub fn add(&mut self, net: &str, path: &[Point]) {
        let e = self.edges.entry(net.to_string()).or_default();
        for w in path.windows(2) {
            for (a, b) in [(w[0], w[1]), (w[1], w[0])] {
                e.entry(a).or_default().insert(b);
                self.owner.entry(a).or_default().insert(net.to_string());
            }
        }
    }

    /// Si p es extremo, esquina, union o pin de la red
    fn node(&self, net: &str, p: &Point) -> bool {
        if self.pin.contains_key(p) || self.fixed.contains(p) {
            return true;
        }
        let n: Vec<&Point> = self.edges[net].get(p).into_iter().flatten().collect();
        n.len() != 2 || !(n[0].0 == n[1].0 || n[0].1 == n[1].1)
    }

    fn crossed(&self, net: &str, p: &Point) -> bool {
        self.owner.get(p).is_some_and(|o| o.iter().any(|n| n != net))
    }

    fn free(&self, net: &str, p: &Point, d: Point) -> bool {
        if let Some(n) = self.pin.get(p) {
            return n == net;
        }
        if self.block.contains(p) {
            return false;
        }
        self.owner.get(p).into_iter().flatten().filter(|o| *o != net).all(|o| {
            // Si va en paralelo, los dos cables se solaparian
            !self.node(o, p) && self.edges[o][p].first().is_some_and(|q| (q.1 == p.1) != (d.1 == 0))
        })
    }

    fn route(&self, net: &str, tree: &HashSet<Point>, goals: &[Point]) -> Option<Vec<Point>> {
        const NONE: Point = (0, 0);
        let guess = |p: &Point| goals.iter().map(|g| length(&(*p, *g))).min().unwrap_or(0) / G;
        let mut heap = BinaryHeap::new();
        let mut best: HashMap<(Point, Point), i32> = HashMap::new();
        let mut prev: HashMap<(Point, Point), (Point, Point)> = HashMap::new();
        for s in tree {
            heap.push(Reverse((guess(s), 0, *s, NONE)));
            best.insert((*s, NONE), 0);
        }
        while let Some(Reverse((_, cost, p, d))) = heap.pop() {
            if best.get(&(p, d)).is_some_and(|b| *b < cost) {
                continue;
            }
            if goals.contains(&p) {
                let (mut path, mut at) = (vec![p], (p, d));
                while let Some(q) = prev.get(&at) {
                    at = *q;
                    path.push(at.0);
                }
                path.reverse();
                return Some(path);
            }
            let here = self.crossed(net, &p);
            for n in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
                if d != NONE && n == (-d.0, -d.1) {
                    continue;
                }
                let q = (p.0 + n.0 * G, p.1 + n.1 * G);
                let inside =
                    self.lim[0] <= q.0 && q.0 <= self.lim[2] && self.lim[1] <= q.1 && q.1 <= self.lim[3];
                if !inside || tree.contains(&q) {
                    continue;
                }
                let bend = d != NONE && n != d;
                // No se puede girar ni nacer sobre un cruce
                if here && (bend || d == NONE) {
                    continue;
                }
                let cross = self.crossed(net, &q);
                if !self.free(net, &q, n) || cross && goals.contains(&q) {
                    continue;
                }
                let k = cost + 1 + 4 * i32::from(bend) + 6 * i32::from(cross) + 2 * i32::from(self.soft.contains(&q));
                if best.get(&(q, n)).is_none_or(|b| k < *b) {
                    best.insert((q, n), k);
                    prev.insert((q, n), (p, d));
                    heap.push(Reverse((k + guess(&q), k, q, n)));
                }
            }
        }
        None
    }

    /// Tramos rectos de una red, de nodo a nodo
    pub fn segments(&self, net: &str) -> Vec<Segment> {
        let Some(e) = self.edges.get(net) else { return Vec::new() };
        let mut points: Vec<&Point> = e.keys().collect();
        points.sort_unstable();
        let (mut out, mut seen) = (Vec::new(), HashSet::new());
        for &p in points.into_iter().filter(|p| self.node(net, p)) {
            for &first in &e[&p] {
                if seen.contains(&(p, first)) {
                    continue;
                }
                let d = (first.0 - p.0, first.1 - p.1);
                let (mut a, mut q) = (p, first);
                loop {
                    seen.insert((a, q));
                    seen.insert((q, a));
                    if self.node(net, &q) {
                        break;
                    }
                    (a, q) = (q, (q.0 + d.0, q.1 + d.1));
                }
                out.push((p.min(q), p.max(q)));
            }
        }
        out
    }

    /// Tramo corto que sale de un pin, para una masa o una etiqueta
    fn stub(&mut self, net: &str, pos: Point, out: Point, n: i32) -> Result<Segment, String> {
        let path: Vec<Point> = (0..=n).map(|i| (pos.0 + out.0 * G * i, pos.1 + out.1 * G * i)).collect();
        let taken = |q: &Point| self.block.contains(q) || self.pin.contains_key(q) || self.owner.contains_key(q);
        if path[1..].iter().any(taken) {
            return Err(format!("No hay sitio para conectar la red {net} en {pos:?}; separa los componentes"));
        }
        self.add(net, &path);
        Ok((pos, path[n as usize]))
    }
}

pub struct Connections {
    pub grounds: Vec<(Point, i32)>,
    pub labels: HashSet<(String, Segment)>,
}

/// Conecta los pines de nets. known: redes que ya existian y los puntos desde los que se puede salir.
/// De nets se quitan las redes que no llevan cables.
pub fn connect(
    r: &mut Router,
    nets: &mut Nets,
    label_nets: &[String],
    notes: &mut Vec<String>,
    known: &HashMap<String, HashSet<Point>>,
) -> Result<Connections, String> {
    let (mut grounds, mut labels) = (Vec::new(), HashSet::new());
    let sorted = |s: Segment| (s.0.min(s.1), s.0.max(s.1));
    for (pos, out, who) in nets.shift_remove("gnd").unwrap_or_default() {
        let g = if out == (0, 1) {
            pos
        } else if out.1 == 0 {
            r.stub("gnd", pos, out, 2)?.1
        } else {
            r.stub("gnd", pos, out, 1)?.1
        };
        let up = out == (0, -1);
        grounds.push((g, if up { 2 } else { 0 }));
        for x in [-G, 0, G] {
            for y in [0, G, 2 * G] {
                let q = (g.0 + x, g.1 + if up { -y } else { y });
                let own = r.edges.get("gnd").is_some_and(|e| e.contains_key(&q));
                if r.pin.contains_key(&q) || own {
                    continue;
                }
                if r.owner.contains_key(&q) {
                    return Err(format!("La masa de {who} choca con otra conexion"));
                }
                r.block.insert(q);
            }
        }
    }
    for n in label_nets {
        let pins = nets.shift_remove(n).ok_or_else(|| format!("label_nets: no existe la red {n}"))?;
        for (pos, out, _) in pins {
            labels.insert((n.clone(), sorted(r.stub(n, pos, out, 2)?)));
        }
    }

    // Primero las redes con menos pines y mas cortas
    let mut order: Vec<&String> = nets.keys().collect();
    order.sort_by_key(|n| {
        let v = &nets[*n];
        let spread: i64 = v.iter().flat_map(|a| v.iter().map(|b| length(&(a.0, b.0)) as i64)).sum();
        (v.len(), spread)
    });
    for n in order {
        let pins = &nets[n];
        let exits: HashMap<Point, Point> = pins.iter().map(|p| (p.0, p.1)).collect();
        let mut todo: Vec<Point> = exits.keys().copied().collect();
        todo.sort_unstable();
        let mut tree = match known.get(n) {
            Some(k) => k.clone(),
            None => HashSet::from([todo.remove(0)]),
        };
        todo.retain(|q| !tree.contains(q));
        while !todo.is_empty() {
            let Some(path) = r.route(n, &tree, &todo) else {
                if known.contains_key(n) && n.starts_with('_') {
                    return Err(format!(
                        "No encuentro camino hasta {}; mueve el componente nuevo o pon una etiqueta a esa red",
                        pins[0].2
                    ));
                }
                notes.push(format!("La red {n} no cabia cableada: he usado etiquetas"));
                let first = if known.contains_key(n) { None } else { tree.iter().min().copied() };
                for q in first.into_iter().chain(todo) {
                    if !r.edges.get(n).is_some_and(|e| e.contains_key(&q)) {
                        let out = *exits.get(&q).ok_or_else(|| format!("No se pudo conectar {n}"))?;
                        labels.insert((n.clone(), sorted(r.stub(n, q, out, 2)?)));
                    }
                }
                break;
            };
            r.add(n, &path);
            tree.extend(path);
            todo.retain(|q| !tree.contains(q));
        }
    }
    Ok(Connections { grounds, labels })
}

/// Busca sitio a las etiquetas
pub struct Placer {
    pub busy: Vec<Area>,
    pub lines: Vec<Segment>,
}

pub struct Label {
    pub x: i32,
    pub y: i32,
    pub offset: i32,
    pub on: Segment,
}

impl Placer {
    pub fn new(r: &Router, busy: Vec<Area>) -> Placer {
        Placer { busy, lines: r.edges.keys().flat_map(|n| r.segments(n)).collect() }
    }

    /// Elige el sitio que menos estorba a textos, simbolos y cables
    pub fn place(&mut self, net: &str, segments: &[Segment]) -> Label {
        let w = 9 * chars(net) + 6;
        let mut best: Option<(f64, Label, Area)> = None;
        for &(a, b) in segments {
            let size = length(&(a, b));
            let flat = a.1 == b.1;
            for off in (G..size.max(2 * G)).step_by(G as usize) {
                let (x, y) = if flat { (a.0 + off, a.1) } else { (a.0, a.1 + off) };
                let spots: &[Point] = if flat {
                    &[(x - w / 2, y - 28), (x - w / 2, y + 10)]
                } else {
                    &[(x + 10, y - 10), (x - w - 10, y - 10), (x + 10, y + 12), (x + 10, y - 34)]
                };
                for (i, &(lx, ly)) in spots.iter().enumerate() {
                    let area = [lx - 3, ly, lx + w, ly + 18];
                    let over = self.busy.iter().filter(|o| overlap(&area, o)).count();
                    let wires = self.lines.iter().filter(|(p, q)| {
                        overlap(&area, &[p.0 - 1, p.1 - 1, q.0 + 1, q.1 + 1])
                    });
                    let fixed = 50 * over + 20 * wires.count() + i + if flat { 0 } else { 3 };
                    let cost = fixed as f64 + (off as f64 - size as f64 / 2.0).abs() / 100.0;
                    if best.as_ref().is_none_or(|b| cost < b.0) {
                        best = Some((cost, Label { x: lx, y: ly, offset: off, on: (a, b) }, area));
                    }
                }
            }
        }
        let (_, label, area) = best.expect("una red con etiqueta tiene algun tramo");
        self.busy.push(area);
        label
    }
}

/// El tramo mas largo, mejor si es horizontal
pub fn main_segment(segments: &[Segment]) -> Option<Segment> {
    let key = |s: &Segment| (s.0 .1 == s.1 .1, length(s));
    segments.iter().copied().reduce(|m, s| if key(&s) > key(&m) { s } else { m })
}

/// Secciones de un esquema nuevo, listas para escribir
pub struct Schematic {
    pub parts: Vec<Part>,
    pub components: Vec<String>,
    pub wires: Vec<String>,
    pub diagrams: Vec<String>,
    pub paintings: Vec<String>,
    pub notes: Vec<String>,
    pub view: Area,
}

pub fn ground_line(&((x, y), rot): &(Point, i32)) -> String {
    format!("<GND * 1 {x} {y} 0 0 0 {rot}>")
}

pub fn build(
    components: &[Value],
    label_nets: &[String],
    analyses: &[Value],
    plots: &[Value],
    title: &str,
) -> Result<Schematic, String> {
    if components.is_empty() {
        return Err("No hay componentes".into());
    }
    let parts = components
        .iter()
        .map(|c| Part::new(c.as_object().ok_or("Cada componente debe ser un objeto")?))
        .collect::<Result<Vec<_>, String>>()?;
    let mut names = HashSet::new();
    if !parts.iter().all(|p| names.insert(p.body.name.to_lowercase())) {
        return Err("Hay nombres de componente repetidos".into());
    }
    for (i, a) in parts.iter().enumerate() {
        if let Some(b) = parts[i + 1..].iter().find(|b| overlap(&a.body.area, &b.body.area)) {
            return Err(format!("{} y {} se solapan; separalos", a.body.name, b.body.name));
        }
    }
    let mut r = Router::new(parts.iter().map(|p| &p.body))?;
    let mut nets = collect_nets(&parts);
    if !nets.contains_key("gnd") {
        return Err("Falta la red gnd".into());
    }
    let mut notes = Vec::new();
    let single: Vec<String> = nets
        .iter()
        .filter(|(n, v)| v.len() == 1 && *n != "gnd")
        .map(|(n, v)| format!("{} ({n})", v[0].2))
        .collect();
    if !single.is_empty() {
        notes.push(format!("Pines sin conectar a nada mas: {}", single.join(", ")));
    }

    let made = connect(&mut r, &mut nets, label_nets, &mut notes, &HashMap::new())?;
    let mut busy: Vec<Area> = parts.iter().map(|p| p.body.area).collect();
    busy.extend(parts.iter().map(|p| p.body.text_area()));
    let mut placer = Placer::new(&r, busy);
    let tagged: HashSet<&String> = made.labels.iter().map(|l| &l.0).collect();
    let mut wires = Vec::new();
    for n in r.edges.keys() {
        let segs = r.segments(n);
        let is_tagged = tagged.contains(n);
        let mut marked: HashSet<Segment> = made.labels.iter().filter(|l| l.0 == *n).map(|l| l.1).collect();
        let named = n != "gnd" && !n.starts_with('_');
        if named && !is_tagged {
            marked.extend(main_segment(&segs));
        } else if is_tagged && nets.contains_key(n) {
            marked.extend(segs.first()); // parte cableada de una red mixta
        }
        let mut labels: HashMap<Segment, String> = HashMap::new();
        for s in &segs {
            if marked.contains(s) {
                let l = placer.place(n, if named && !is_tagged { &segs } else { std::slice::from_ref(s) });
                labels.insert(l.on, format!("\"{n}\" {} {} {} \"\"", l.x, l.y, l.offset));
            }
        }
        for s in &segs {
            let label = labels.get(s).map_or("\"\" 0 0 0 \"\"", String::as_str);
            wires.push(format!("<{} {} {} {} {label}>", s.0 .0, s.0 .1, s.1 .0, s.1 .1));
        }
    }
    for (n, v) in &nets {
        if !r.edges.contains_key(n) && v.iter().any(|p| p.0 != v[0].0) {
            return Err(format!("No se pudo conectar {n}"));
        }
    }

    let edge = |f: fn(&Body) -> i32| parts.iter().map(move |p| f(&p.body));
    let left = edge(|b| b.area[0]).min().unwrap();
    let top = edge(|b| b.area[1]).min().unwrap();
    let right = edge(|b| b.area[2]).max().unwrap() + 160;
    let bottom = nearest((edge(|b| b.area[3].max(b.text_area()[3])).max().unwrap() + 70) as f64);
    let start = nearest(left as f64);

    let mut lines: Vec<String> = made.grounds.iter().map(ground_line).collect();
    lines.extend(parts.iter().map(Part::line));
    let extras = extras(analyses, plots, 0, (start, bottom))?;
    lines.extend(extras.analyses);
    let (x, y) = extras.end;
    let diagrams = extras.diagrams;
    let mut paintings = Vec::new();
    if !title.is_empty() {
        let safe: String = title.chars().map(|c| if "<>\"\r\n".contains(c) { ' ' } else { c }).collect();
        paintings.push(format!("<Text {start} {} 16 #000000 0 \"{safe}\">", top - 100));
    }
    let view = [left - 60, top - 140, x.max(right), y + 80];
    Ok(Schematic { parts, components: lines, wires, diagrams, paintings, notes, view })
}

pub struct Extras {
    pub analyses: Vec<String>,
    pub diagrams: Vec<String>,
    end: Point,
}

/// Bloques de simulacion en fila y, debajo, las graficas. Los nombres se numeran a partir de first + 1.
pub fn extras(analyses: &[Value], plots: &[Value], first: usize, (left, top): Point) -> Result<Extras, String> {
    let mut lines = Vec::new();
    let mut below = top;
    for (i, a) in analyses.iter().enumerate() {
        let (line, rows) = analysis_line(a, first + i, (left + 220 * i as i32, top))?;
        lines.push(line);
        // 47: donde empieza el texto bajo el bloque; 22: alto holgado de cada linea
        below = below.max(nearest(f64::from(top + 47 + 22 * rows)));
    }
    let (mut x, y) = (left + 60, below + 260);
    let mut diagrams = Vec::new();
    for p in plots {
        diagrams.extend(plot_lines(p, (x, y))?);
        x += 480;
    }
    Ok(Extras { analyses: lines, diagrams, end: (x, y) })
}

fn analysis_line(a: &Value, i: usize, (x, y): Point) -> Result<(String, i32), String> {
    let (model, short) = match a["type"].as_str() {
        Some("tran") => (".TR", "TR"),
        Some("ac") => (".AC", "AC"),
        Some("op") => (".DC", "DC"),
        _ => return Err("Tipo de analisis: tran, ac u op".into()),
    };
    let mut props: Vec<(&str, String, bool)> =
        catalog::properties(model).iter().map(|p| (p.0, p.1.to_string(), p.2)).collect();
    for (k, v) in a.as_object().into_iter().flatten().filter(|p| p.0 != "type") {
        let (key, v) = (if k == "scale" { "type" } else { k }, as_text(v));
        match props.iter_mut().find(|p| p.0.eq_ignore_ascii_case(key)) {
            Some(p) if !unsafe_text(&v) => p.1 = v,
            _ => {
                let all: Vec<&str> = props.iter().map(|p| p.0).collect();
                return Err(format!("Parametro de analisis no valido: {k}. Validos: {}, scale", all.join(", ")));
            }
        }
    }
    let values: String = props.iter().map(|p| format!(" \"{}\" {}", p.1, i32::from(p.2))).collect();
    let rows = 1 + props.iter().filter(|p| p.2).count() as i32;
    Ok((format!("<{model} {short}{} 1 {x} {y} 0 47 0 0{values}>", i + 1), rows))
}

fn plot_lines(p: &Value, (x, y): Point) -> Result<Vec<String>, String> {
    const COLORS: [&str; 4] = ["#0000ff", "#ff0000", "#008000", "#aa00aa"];
    let kind = match &p["analysis"] {
        Value::Null => "tran",
        v => v.as_str().filter(|k| ["tran", "ac", "op", "dc"].contains(k)).ok_or("Analisis de grafica no valido")?,
    };
    let axis = match &p["xlim"] {
        Value::Null => "1 0 1 1".to_string(),
        v => match v.as_array().map(Vec::as_slice) {
            Some([a, b]) if a.is_number() && b.is_number() => {
                let (a, b) = (a.as_f64().unwrap_or(0.0), b.as_f64().unwrap_or(0.0));
                let step: f64 = format!("{:.5e}", (b - a) / 5.0).parse().unwrap_or(0.0);
                format!("0 {a} {step} {b}")
            }
            _ => return Err("xlim debe ser [minimo, maximo]".into()),
        },
    };
    let log = i32::from(kind == "ac");
    let mut out = vec![format!(
        "<Rect {x} {y} 380 220 3 #c0c0c0 1 {log}0 {axis} 1 0 1 1 1 0 1 1 315 0 225 0 0 0 \"\" \"\" \"\">"
    )];
    for (j, v) in p["vectors"].as_array().ok_or("Falta vectors en una grafica")?.iter().enumerate() {
        let v = as_text(v).to_lowercase();
        let name = v.strip_prefix("v(").or_else(|| v.strip_prefix("i(")).and_then(|n| n.strip_suffix(')'));
        if !name.is_some_and(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')) {
            return Err(format!("Curva no valida: {v}. Usa v(red) o i(fuente)"));
        }
        // Qucs-S solo antepone el analisis en tran y ac
        let prefix = if log == 1 || kind == "tran" { format!("{kind}.") } else { String::new() };
        out.push(format!("\t<\"ngspice/{prefix}{v}\" {} 0 3 0 0 0>", COLORS[j % 4]));
    }
    out.push("  </Rect>".into());
    Ok(out)
}

/// Comprueba que dos nombres de red se corresponden siempre uno a uno
#[derive(Default)]
pub struct Pairing {
    forward: HashMap<String, String>,
    back: HashMap<String, String>,
}

impl Pairing {
    pub fn matches(&mut self, a: &str, b: &str) -> bool {
        self.forward.entry(a.into()).or_insert_with(|| b.into()) == b
            && self.back.entry(b.into()).or_insert_with(|| a.into()) == a
    }
}

/// Compara las conexiones pedidas con las que ve Qucs-S
pub fn check(parts: &[Part], netlist: &str) -> Vec<String> {
    let mut lines: HashMap<String, Vec<&str>> = HashMap::new();
    for l in netlist.split(".control").next().unwrap_or_default().lines() {
        let mut w = l.split_whitespace();
        if let Some(first) = w.next().filter(|f| !f.starts_with(['*', '.', '+'])) {
            lines.insert(first.to_lowercase(), w.collect());
        }
    }
    let inputs = Regex::new(r"V\((\S+?),(\S+?)\)").unwrap();
    let (mut pairs, mut bad) = (Pairing::default(), Vec::new());
    pairs.matches("gnd", "0");
    for p in parts {
        let name = &p.body.name;
        let n = name.to_lowercase();
        let (order, got): (&[&str], Option<Vec<String>>) = if p.kind.name == "OpAmp" {
            let got = lines.get(&format!("b_{n}")).and_then(|w| {
                let text = w.join(" ");
                let m = inputs.captures(&text)?;
                Some(vec![w[0].to_string(), m[1].to_string(), m[2].to_string()])
            });
            (&["out", "in+", "in-"], got)
        } else {
            let prefix = match p.kind.name {
                "IProbe" => "v",
                "NMOS" | "PMOS" => "m",
                "NPN" | "PNP" => "q",
                "VCVS" => "e",
                "VCCS" => "g",
                "Switch" => "s",
                "Idc" => "i",
                other => &other[..1],
            }
            .to_lowercase();
            let long = format!("{prefix}{n}");
            let found = if p.kind.name == "IProbe" { None } else { lines.get(&n) }.or_else(|| lines.get(&long));
            let got = found.filter(|w| w.len() >= p.kind.order.len());
            (p.kind.order, got.map(|w| w.iter().map(|s| s.to_string()).collect()))
        };
        let Some(got) = got else {
            bad.push(format!("{name} no aparece en el netlist"));
            continue;
        };
        for (k, node) in order.iter().zip(got) {
            let node = node.to_lowercase();
            let node = if node == "gnd" { "0" } else { &node };
            let net = p.net(k);
            if !pairs.matches(net, node) {
                bad.push(format!("{name}.{k}: esperaba {net}, Qucs-S ve {node}"));
            }
        }
    }
    bad
}

pub type Names = IndexSet<String>;
