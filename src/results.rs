// SPDX-License-Identifier: GPL-2.0-or-later
//! Lectura de los resultados de ngspice y medidas.
use serde_json::{json, Value};
use std::collections::HashSet;
use std::f64::consts::PI;
use std::fmt::Write;
use std::path::Path;

/// Numero complejo. Los resultados reales tienen parte imaginaria cero.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct C(pub f64, pub f64);

impl C {
    fn abs(self) -> f64 {
        self.0.hypot(self.1)
    }
}

pub type Vectors = Vec<(String, Vec<C>)>;

/// Primer conjunto de resultados de un archivo .raw binario
pub fn read_raw(path: &Path) -> Result<Vectors, String> {
    let data = std::fs::read(path).map_err(|e| format!("No puedo leer los resultados: {e}"))?;
    parse_raw(&data).ok_or_else(|| "El archivo de resultados no se entiende o esta incompleto".into())
}

fn parse_raw(data: &[u8]) -> Option<Vectors> {
    const MARK: &[u8] = b"Binary:\n";
    let start = data.windows(MARK.len()).position(|w| w == MARK)?;
    let head = String::from_utf8_lossy(&data[..start]);
    let field = |name: &str| head.lines().find_map(|l| l.strip_prefix(name)).map(str::trim);
    let vars: usize = field("No. Variables:")?.parse().ok()?;
    let points: usize = field("No. Points:")?.split_whitespace().next()?.parse().ok()?;
    let complex = field("Flags:")?.contains("complex");
    let names: Vec<String> = head
        .rsplit("Variables:")
        .next()?
        .lines()
        .filter(|l| l.split_whitespace().count() >= 3)
        .filter_map(|l| l.split_whitespace().nth(1).map(str::to_lowercase))
        .collect();
    let width = if complex { 16 } else { 8 };
    let size = vars.checked_mul(points)?.checked_mul(width)?;
    let body = data.get(start + MARK.len()..)?.get(..size)?;
    if names.len() != vars || vars == 0 || points == 0 {
        return None;
    }
    let f = |b: &[u8]| f64::from_le_bytes(b.try_into().unwrap());
    Some(
        names
            .into_iter()
            .enumerate()
            .map(|(k, n)| {
                let v = body.chunks_exact(width * vars).map(|row| {
                    let b = &row[k * width..][..width];
                    C(f(&b[..8]), if complex { f(&b[8..]) } else { 0.0 })
                });
                (n, v.collect())
            })
            .collect(),
    )
}

// ---------------------------------------------------------------- datos para las graficas
/// Nombre de una senal tal como lo escribe Qucs-S
pub fn curve_name(raw: &str) -> String {
    let n = raw.to_lowercase().replace(':', "_");
    let n = n.strip_suffix("#branch").map_or(n.clone(), |b| format!("i({b})"));
    // La sonda PR1 es la fuente VPr1 en ngspice
    match n.strip_prefix("i(vpr").or_else(|| n.strip_prefix("v(vpr")) {
        Some(r) if r.starts_with(|c: char| c.is_ascii_digit()) => format!("{}pr{r}", &n[..2]),
        _ => n,
    }
}

/// Conjunto de datos de Qucs-S con las senales pedidas
pub fn dataset(runs: &[(&str, Vectors)], wanted: &HashSet<String>, version: &str) -> String {
    let mut out = format!("<Qucs Dataset {version}>\n");
    for (kind, vectors) in runs {
        let prefix = if ["tran", "ac"].contains(kind) { format!("{kind}.") } else { String::new() };
        let complex = *kind == "ac";
        let curves = vectors.iter().map(|v| (curve_name(&v.0), &v.1)).filter(|v| wanted.contains(&v.0));
        if *kind == "op" {
            if !runs.iter().any(|r| r.0 == "dc") {
                curves.for_each(|(n, v)| block(&mut out, &format!("indep {n} {}", v.len()), v, false));
            }
            continue;
        }
        let Some((x, values)) = vectors.first() else { continue };
        let x = curve_name(x);
        block(&mut out, &format!("indep {x} {}", values.len()), values, false);
        curves.for_each(|(n, v)| block(&mut out, &format!("dep {prefix}{n} {x}"), v, complex));
    }
    out
}

fn block(out: &mut String, head: &str, values: &[C], complex: bool) {
    let _ = writeln!(out, "<{head}>");
    for v in values {
        let _ = if complex {
            let sign = if v.1 < 0.0 { '-' } else { '+' };
            writeln!(out, "{}{sign}j{}", exponent(v.0), exponent(v.1.abs()))
        } else {
            writeln!(out, "{}", exponent(v.0))
        };
    }
    let _ = writeln!(out, "</{}>", head.split(' ').next().unwrap_or_default());
}

/// Como %.12e en C: exponente con signo y al menos dos cifras
fn exponent(x: f64) -> String {
    let s = format!("{x:.12e}");
    match s.split_once('e') {
        Some((m, e)) => {
            let (sign, digits) = e.strip_prefix('-').map_or(('+', e), |d| ('-', d));
            format!("{m}e{sign}{digits:0>2}")
        }
        None => s, // inf, NaN
    }
}

// ---------------------------------------------------------------- expresiones
enum Term {
    Number(f64),
    Vector(Vec<C>),
}

fn combine(a: Term, b: Term, op: u8) -> Result<Term, String> {
    let f = |x: C, y: C| match op {
        b'+' => C(x.0 + y.0, x.1 + y.1),
        b'-' => C(x.0 - y.0, x.1 - y.1),
        b'*' => C(x.0 * y.0 - x.1 * y.1, x.0 * y.1 + x.1 * y.0),
        _ if y.1 == 0.0 => C(x.0 / y.0, x.1 / y.0),
        _ => {
            let d = y.0 * y.0 + y.1 * y.1;
            C((x.0 * y.0 + x.1 * y.1) / d, (x.1 * y.0 - x.0 * y.1) / d)
        }
    };
    if op == b'/' {
        let zero = match &b {
            Term::Number(n) => *n == 0.0,
            Term::Vector(v) => v.contains(&C(0.0, 0.0)),
        };
        if zero {
            return Err("La expresion divide por cero en algun punto".into());
        }
    }
    Ok(match (a, b) {
        (Term::Number(x), Term::Number(y)) => Term::Number(f(C(x, 0.0), C(y, 0.0)).0),
        (Term::Number(x), Term::Vector(v)) => Term::Vector(v.into_iter().map(|y| f(C(x, 0.0), y)).collect()),
        (Term::Vector(v), Term::Number(y)) => Term::Vector(v.into_iter().map(|x| f(x, C(y, 0.0))).collect()),
        (Term::Vector(v), Term::Vector(w)) => Term::Vector(v.into_iter().zip(w).map(|(x, y)| f(x, y)).collect()),
    })
}

struct Parser<'a> {
    text: &'a [u8],
    pos: usize,
    depth: usize,
    vec: &'a Vectors,
}

const SYNTAX: &str = "Expresion no admitida: usa v(red), i(fuente), numeros y + - * /";

impl Parser<'_> {
    fn peek(&mut self) -> Option<u8> {
        while self.text.get(self.pos).is_some_and(u8::is_ascii_whitespace) {
            self.pos += 1;
        }
        self.text.get(self.pos).copied()
    }

    fn sum(&mut self) -> Result<Term, String> {
        let mut a = self.product()?;
        while let Some(op @ (b'+' | b'-')) = self.peek() {
            self.pos += 1;
            a = combine(a, self.product()?, op)?;
        }
        Ok(a)
    }

    fn product(&mut self) -> Result<Term, String> {
        let mut a = self.atom()?;
        while let Some(op @ (b'*' | b'/')) = self.peek() {
            self.pos += 1;
            a = combine(a, self.atom()?, op)?;
        }
        Ok(a)
    }

    fn atom(&mut self) -> Result<Term, String> {
        self.depth += 1;
        if self.depth > 200 {
            return Err(SYNTAX.into());
        }
        let r = match self.peek() {
            Some(b'-') => {
                self.pos += 1;
                let a = self.atom()?;
                combine(Term::Number(-1.0), a, b'*')
            }
            Some(b'(') => {
                self.pos += 1;
                let a = self.sum()?;
                if self.peek() != Some(b')') {
                    return Err(SYNTAX.into());
                }
                self.pos += 1;
                Ok(a)
            }
            Some(b'0'..=b'9' | b'.') => self.number(),
            Some(b'v' | b'V' | b'i' | b'I') => self.vector(),
            _ => Err(SYNTAX.into()),
        };
        self.depth -= 1;
        r
    }

    fn number(&mut self) -> Result<Term, String> {
        let s = &self.text[self.pos..];
        let digits = |mut i: usize| {
            while s.get(i).is_some_and(u8::is_ascii_digit) {
                i += 1;
            }
            i
        };
        let mut n = digits(0);
        if s.get(n) == Some(&b'.') {
            n = digits(n + 1);
        }
        if matches!(s.get(n), Some(b'e' | b'E')) {
            let e = n + 1 + usize::from(matches!(s.get(n + 1), Some(b'+' | b'-')));
            if digits(e) > e {
                n = digits(e);
            }
        }
        self.pos += n;
        let text = std::str::from_utf8(&s[..n]).unwrap_or_default();
        text.parse().map(Term::Number).map_err(|_| SYNTAX.into())
    }

    fn vector(&mut self) -> Result<Term, String> {
        let kind = self.text[self.pos].to_ascii_lowercase() as char;
        self.pos += 1;
        let rest = &self.text[self.pos..];
        if rest.first() != Some(&b'(') {
            return Err(SYNTAX.into());
        }
        let end = rest.iter().position(|&b| b == b')').ok_or(SYNTAX)?;
        let name = String::from_utf8_lossy(&rest[1..end]).trim().to_lowercase();
        self.pos += end + 1;
        if name == "0" || name == "gnd" {
            return Ok(Term::Number(0.0));
        }
        let key = format!("{kind}({name})");
        match self.vec.iter().find(|v| v.0 == key) {
            Some(v) => Ok(Term::Vector(v.1.clone())),
            None => {
                let mut all: Vec<&str> = self.vec.iter().map(|v| v.0.as_str()).collect();
                all.sort_unstable();
                Err(format!("No existe {key}. Disponibles: {}", all.join(", ")))
            }
        }
    }
}

/// Expresion con v(red), i(fuente), numeros y + - * /, punto a punto.
pub fn evaluate(expr: &str, vec: &Vectors) -> Result<Vec<C>, String> {
    let mut p = Parser { text: expr.as_bytes(), pos: 0, depth: 0, vec };
    let r = p.sum()?;
    if p.peek().is_some() {
        return Err(SYNTAX.into());
    }
    Ok(match r {
        Term::Number(n) => vec![C(n, 0.0); vec[0].1.len()],
        Term::Vector(v) => v,
    })
}

// ---------------------------------------------------------------- medidas
fn interp(x: f64, xs: &[f64], ys: &[f64]) -> f64 {
    let last = xs.len() - 1;
    if x <= xs[0] {
        return ys[0];
    }
    if x >= xs[last] {
        return ys[last];
    }
    let k = xs.partition_point(|&v| v < x).clamp(1, last);
    let (x0, x1) = (xs[k - 1], xs[k]);
    if x1 == x0 {
        ys[k]
    } else {
        ys[k - 1] + (ys[k] - ys[k - 1]) * (x - x0) / (x1 - x0)
    }
}

/// Suma compensada (Neumaier): hay muchos puntos y los armonicos pueden ser muy pequenos
fn sum(values: impl Iterator<Item = f64>) -> f64 {
    let (mut s, mut c) = (0.0f64, 0.0);
    for v in values {
        let t = s + v;
        c += if s.abs() >= v.abs() { (s - t) + v } else { (v - t) + s };
        s = t;
    }
    s + c
}

fn round(x: f64, digits: usize) -> f64 {
    format!("{x:.digits$}").parse().unwrap_or(x)
}

pub fn measure_ac(vec: &Vectors, expr: &str, at: &[f64]) -> Result<Value, String> {
    let y = evaluate(expr, vec)?;
    let f: Vec<f64> = vec[0].1.iter().map(|v| v.abs()).collect();
    let lf: Vec<f64> = f.iter().map(|v| v.max(1e-300).log10()).collect();
    let db: Vec<f64> = y.iter().map(|v| 20.0 * v.abs().max(1e-300).log10()).collect();
    let mut ph: Vec<f64> = Vec::with_capacity(y.len());
    for v in &y {
        let p = v.1.atan2(v.0).to_degrees();
        ph.push(match ph.last() {
            Some(l) => p + 360.0 * ((l - p) / 360.0).round_ties_even(),
            None => p,
        });
    }
    if !at.is_empty() {
        if at.iter().any(|q| *q <= 0.0) {
            return Err("Las frecuencias de at deben ser positivas".into());
        }
        return Ok(at
            .iter()
            .map(|q| {
                let x = q.log10();
                json!({"f": q, "dB": round(interp(x, &lf, &db), 3), "fase": round(interp(x, &lf, &ph), 2)})
            })
            .collect());
    }
    let i = (0..db.len()).fold(0, |m, k| if db[k] > db[m] { k } else { m });
    let cut = (i..db.len()).find(|&k| db[k] < db[i] - 3.0103).map(|j| {
        let x = interp(3.0103, &[db[i] - db[j - 1], db[i] - db[j]], &lf[j - 1..=j]);
        10f64.powf(x)
    });
    Ok(json!({"max_dB": db[i], "f_max": f[i], "f_-3dB_superior": cut}))
}

pub struct Window {
    pub start: Option<f64>,
    pub stop: Option<f64>,
    pub fundamental: Option<f64>,
    pub harmonics: i64,
}

pub fn measure_tran(vec: &Vectors, expr: &str, win: &Window) -> Result<Value, String> {
    let x: Vec<f64> = vec[0].1.iter().map(|v| v.0).collect();
    let y: Vec<f64> = evaluate(expr, vec)?.iter().map(|v| v.0).collect();
    let end = x[x.len() - 1];
    let (mut a, b) = (win.start.unwrap_or(x[0]), win.stop.unwrap_or(end));
    if !(x[0] <= a && a < b && b <= end * (1.0 + 1e-9)) {
        return Err(format!("Intervalo fuera de la simulacion: {} a {end} s", x[0]));
    }
    let b = b.min(end);
    let fundamental = win.fundamental.filter(|f| *f != 0.0);
    if let Some(f) = fundamental {
        let n = ((b - a) * f + 1e-6).floor();
        if n < 1.0 {
            return Err("El intervalo no contiene un periodo completo".into());
        }
        a = b - n / f;
    }
    let (mut k0, k1) = (x.partition_point(|&v| v < a), x.partition_point(|&v| v < b));
    if x.get(k0) == Some(&a) {
        k0 += 1;
    }
    let inner = k0.min(k1)..k1;
    let t = [&[a], &x[inner.clone()], &[b]].concat();
    let s = [&[interp(a, &x, &y)], &y[inner], &[interp(b, &x, &y)]].concat();
    // peso de cada punto en la regla del trapecio
    let n = t.len();
    let w: Vec<f64> = (0..n).map(|i| t[(i + 1).min(n - 1)] - t[i.saturating_sub(1)]).collect();
    let k = 0.5 / (b - a);
    let mut r = json!({
        "avg": k * sum(s.iter().zip(&w).map(|(p, q)| p * q)),
        "rms": (k * sum(s.iter().zip(&w).map(|(p, q)| p * p * q))).sqrt(),
        "min": s.iter().copied().fold(f64::INFINITY, f64::min),
        "max": s.iter().copied().fold(f64::NEG_INFINITY, f64::max),
        "desde": a,
        "hasta": b,
    });
    if let Some(f) = fundamental {
        let sw: Vec<f64> = s.iter().zip(&w).map(|(p, q)| p * q).collect();
        let amp: Vec<f64> = (1..=win.harmonics.clamp(2, 50))
            .map(|h| {
                let o = 2.0 * PI * h as f64 * f;
                let c = sum(sw.iter().zip(&t).map(|(v, q)| v * (o * q).cos()));
                let d = sum(sw.iter().zip(&t).map(|(v, q)| v * (o * q).sin()));
                2.0 * k * c.hypot(d)
            })
            .collect();
        r["fundamental"] = json!(amp[0]);
        let some = amp[0] != 0.0;
        let rest = sum(amp[1..].iter().map(|v| v * v)).sqrt();
        r["thd_%"] = json!(some.then(|| 100.0 * rest / amp[0]));
        r["armonicos_%"] = json!(some.then(|| amp[1..].iter().map(|v| round(100.0 * v / amp[0], 4)).collect::<Vec<_>>()));
    }
    Ok(r)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Vectors {
        let t: Vec<f64> = (0..=20000).map(|i| i as f64 * 1e-7).collect();
        let wave = |t: &f64| 3.0 * (2e3 * PI * t).sin() + 0.03 * (4e3 * PI * t).sin() + 1.0;
        vec![
            ("time".into(), t.iter().map(|t| C(*t, 0.0)).collect()),
            ("v(out)".into(), t.iter().map(|t| C(wave(t), 0.0)).collect()),
        ]
    }

    #[test]
    fn distortion_of_a_known_wave() {
        let w = Window { start: None, stop: None, fundamental: Some(1000.0), harmonics: 5 };
        let r = measure_tran(&sample(), "v(OUT)", &w).unwrap();
        let close = |k: &str, v: f64| assert!((r[k].as_f64().unwrap() - v).abs() < 1e-4, "{k}: {}", r[k]);
        close("fundamental", 3.0);
        close("thd_%", 1.0);
        close("avg", 1.0);
    }

    #[test]
    fn expressions() {
        let v = sample();
        assert_eq!(evaluate("-(2+3)*2/4 - -1", &v).unwrap()[0].0, -1.5);
        assert_eq!(evaluate("v(0) + 1e-3", &v).unwrap()[0].0, 1e-3);
        for bad in ["", "v(out", "v(nada)", "2**3", "1/0", "1/v(time)", "__import__('os')", "3 4", "("] {
            assert!(evaluate(bad, &v).is_err(), "{bad}");
        }
        assert!(evaluate(&"(".repeat(100_000), &v).is_err());
    }

    #[test]
    fn broken_files() {
        for bad in ["", "Binary:\n", "Flags: real\nNo. Variables: 9\nNo. Points: 99999999999\nVariables:\nBinary:\n"] {
            assert!(parse_raw(bad.as_bytes()).is_none());
        }
    }
}
