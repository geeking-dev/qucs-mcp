# SPDX-License-Identifier: GPL-2.0-or-later
"""Geometria del esquema: colocar, cablear, editar y comprobar conexiones."""
import heapq
import re

from catalog import CATALOG, TYPES

G = 10                                  # rejilla de Qucs-S
SOURCES = {"Vdc", "Vac", "Vrect", "Vpulse", "Idc"}
SHOWN = 4                               # propiedades visibles como maximo por componente


def _tr(pt, rot, mirror):
    x, y = pt
    if mirror:
        y = -y
    for _ in range(rot % 4):
        x, y = y, -x
    return x, y


class Part:
    def __init__(self, d):
        self.name, self.type = d["name"], d["type"]
        if self.type not in TYPES:
            raise ValueError(f"{self.name}: tipo desconocido {self.type}. Usa list_components.")
        if not re.fullmatch(r"[A-Za-z][A-Za-z0-9_]*", self.name):
            raise ValueError(f"Nombre no valido: {self.name!r}")
        self.model, pins, box, self.order, fixed = TYPES[self.type]
        self.rot = int(d.get("rot", 1 if self.type in SOURCES else 0)) % 4
        self.mirror = bool(d.get("mirror", False))
        if self.mirror and self.type in SOURCES:
            raise ValueError(f"{self.name}: las fuentes no admiten mirror; usa rot")
        self.x, self.y = (round(v / G) * G for v in d["at"])
        self.nets = {str(k): str(v) for k, v in d["pins"].items()}
        if set(self.nets) != set(pins):
            raise ValueError(f"{self.name}: hay que conectar exactamente los pines {sorted(pins)}")
        for n in self.nets.values():
            if not re.fullmatch(r"[A-Za-z_][A-Za-z0-9_]*", n):
                raise ValueError(f"{self.name}: nombre de red no valido {n!r}")
        a, b = _tr(box[:2], self.rot, self.mirror), _tr(box[2:], self.rot, self.mirror)
        self.box = (self.x + min(a[0], b[0]), self.y + min(a[1], b[1]),
                    self.x + max(a[0], b[0]), self.y + max(a[1], b[1]))
        self.pins, self.out = {}, {}
        for k, p in pins.items():
            q = _tr(p, self.rot, self.mirror)
            self.pins[k] = (self.x + q[0], self.y + q[1])
            if self.type == "Switch":
                o = (0, -1 if p[1] < 0 else 1)
            elif abs(p[0]) >= 30:
                o = (-1 if p[0] < 0 else 1, 0)
            else:
                o = (0, -1 if p[1] < 0 else 1)
            self.out[k] = _tr(o, self.rot, self.mirror)
        cat = [list(r) for r in CATALOG[self.model]]
        idx = {r[0].lower(): r for r in cat}
        given = {**fixed, **{k: str(v) for k, v in d.get("props", {}).items()}}
        for k, v in given.items():
            if k.lower() not in idx:
                raise ValueError(f"{self.name}: propiedad desconocida {k}. Validas: {[r[0] for r in cat]}")
            if any(c in v for c in '"<>\n\r'):
                raise ValueError(f"{self.name}: valor no valido en {k}")
            idx[k.lower()][1] = v
        user = [k.lower() for k in d.get("props", {})][:SHOWN]
        for r in cat:
            r[2] = int(r[0].lower() in user)
        self.props = cat
        self.text_h = 14 * (1 + sum(r[2] for r in cat))
        self.text_w = 9 * max([len(self.name)] + [len(r[0]) + len(r[1]) + 1 for r in cat if r[2]])

    def text(self):
        l, t, r, b = self.box
        horizontal = (r - l) > (b - t) and len(self.pins) == 2
        if horizontal or self.type in ("OpAmp", "VCVS", "VCCS"):
            return l + 4, b + 4
        return r + 6, self.y - self.text_h // 2

    def line(self):
        tx, ty = self.text()
        s = f"<{self.model} {self.name} 1 {self.x} {self.y} {tx - self.x} {ty - self.y} {int(self.mirror)} {self.rot}"
        return s + "".join(f' "{v}" {d}' for _, v, d in self.props) + ">"


class Router:
    """Cableado ortogonal con A*. Los cruces solo se permiten en angulo recto y sin nodo."""

    def __init__(self, parts):
        self.block, self.soft = set(), set()
        self.pin = {}
        self.edges = {}                 # red -> {punto: {vecinos}}
        self.owner = {}                 # punto -> {red}
        self.fixed = set()              # extremos de cables que ya existian
        xs, ys = [], []
        for p in parts:
            l, t, r, b = p.box
            for x in range(-(-l // G) * G, r + 1, G):
                for y in range(-(-t // G) * G, b + 1, G):
                    self.block.add((x, y))
            tx, ty = p.text()
            for x in range(tx // G * G, tx + p.text_w + 1, G):
                for y in range(ty // G * G, ty + p.text_h + 1, G):
                    self.soft.add((x, y))
            for k, q in p.pins.items():
                if q in self.pin and self.pin[q] != p.nets[k]:
                    raise ValueError(f"{p.name}: el pin {k} coincide con un pin de otra red en {q}")
                self.pin[q] = p.nets[k]
            xs += [l, r]; ys += [t, b]
        self.lim = (min(xs) - 200, min(ys) - 200, max(xs) + 200, max(ys) + 200)

    def add(self, net, path):
        e = self.edges.setdefault(net, {})
        for a, b in zip(path, path[1:]):
            e.setdefault(a, set()).add(b); e.setdefault(b, set()).add(a)
            self.owner.setdefault(a, set()).add(net); self.owner.setdefault(b, set()).add(net)

    def node(self, net, p):
        """True si p es extremo, esquina, union o pin de la red."""
        n = list(self.edges[net].get(p, ()))
        return p in self.pin or p in self.fixed or len(n) != 2 or not (n[0][0] == n[1][0] or n[0][1] == n[1][1])

    def free(self, net, p, d, straight):
        if p in self.pin:
            return self.pin[p] == net
        if p in self.block:
            return False
        for o in self.owner.get(p, ()):
            if o == net:
                continue
            if self.node(o, p) or not straight:
                return False
            q = next(iter(self.edges[o][p]))
            if (q[1] == p[1]) == (d[1] == 0):   # paralelo: se solaparian
                return False
        return True

    def route(self, net, starts, goals):
        goals = set(goals)
        gx, gy = zip(*goals)
        h = lambda p: min(abs(p[0] - x) + abs(p[1] - y) for x, y in zip(gx, gy)) // G
        heap, best, prev = [], {}, {}
        for s in starts:
            heapq.heappush(heap, (h(s), 0, s, (0, 0))); best[s, (0, 0)] = 0
        tree = set(starts)
        while heap:
            _, c, p, d = heapq.heappop(heap)
            if best.get((p, d), 1e9) < c:
                continue
            if p in goals:
                path = [p]
                while (p, d) in prev:
                    p, d = prev[p, d]; path.append(p)
                return path[::-1]
            for n in ((1, 0), (-1, 0), (0, 1), (0, -1)):
                if d != (0, 0) and (n[0] == -d[0] and n[1] == -d[1]):
                    continue
                q = (p[0] + n[0] * G, p[1] + n[1] * G)
                if not (self.lim[0] <= q[0] <= self.lim[2] and self.lim[1] <= q[1] <= self.lim[3]) or q in tree:
                    continue
                turn = d != (0, 0) and n != d
                other = self.owner.get(p, set()) - {net}
                if (turn or d == (0, 0)) and other:
                    continue            # no se puede girar ni nacer sobre un cruce
                if not self.free(net, q, n, True) or (q in goals and self.owner.get(q, set()) - {net}):
                    continue
                k = c + 1 + 4 * turn + 6 * bool(self.owner.get(q, set()) - {net}) + 2 * (q in self.soft)
                if k < best.get((q, n), 1e9):
                    best[q, n] = k; prev[q, n] = (p, d)
                    heapq.heappush(heap, (k + h(q), k, q, n))
        return None

    def segments(self, net):
        e, out, seen = self.edges.get(net, {}), [], set()
        for p in sorted(e):
            if not self.node(net, p):
                continue
            for q in sorted(e[p]):
                if (p, q) in seen:
                    continue
                d, a = (q[0] - p[0], q[1] - p[1]), p
                while True:
                    seen.add((a, q)); seen.add((q, a))
                    if self.node(net, q):
                        break
                    a, q = q, (q[0] + d[0], q[1] + d[1])
                out.append((min(p, q), max(p, q)))
        return out


def _connect(r, nets, label_nets, notes, known=None):
    """Conecta los pines de nets sobre el router. known: redes existentes -> puntos de partida (o None)."""
    known = known or {}
    gnds, labels = [], []

    def stub(net, pos, out, n=2):
        path = [(pos[0] + out[0] * G * i, pos[1] + out[1] * G * i) for i in range(n + 1)]
        for q in path[1:]:
            if q in r.block or q in r.pin or r.owner.get(q):
                raise ValueError(f"No hay sitio para conectar la red {net} en {pos}; separa los componentes")
        r.add(net, path)
        return path

    for pos, out, who in nets.pop("gnd", []):
        if out == (0, 1):
            g = pos
        elif out[1] == 0:
            stub("gnd", pos, out)
            g = (pos[0] + out[0] * 2 * G, pos[1])
        else:
            stub("gnd", pos, out, 1)
            g = (pos[0], pos[1] - G)
        turn = 2 if out == (0, -1) else 0
        gnds.append(f"<GND * 1 {g[0]} {g[1]} 0 0 0 {turn}>")
        for x in (-G, 0, G):
            for y in (0, G, 2 * G):
                q = (g[0] + x, g[1] + (-y if turn else y))
                if q not in r.pin and q not in r.edges.get("gnd", {}):
                    if r.owner.get(q):
                        raise ValueError(f"La masa de {who} choca con otra conexion")
                    r.block.add(q)
    for n in label_nets:
        if n not in nets:
            raise ValueError(f"label_nets: no existe la red {n}")
        for pos, out, _ in nets.pop(n):
            path = stub(n, pos, out)
            labels.append((n, path[0], path[-1]))

    order = sorted(nets, key=lambda n: (len(nets[n]), sum(
        abs(a[0][0] - b[0][0]) + abs(a[0][1] - b[0][1]) for a in nets[n] for b in nets[n])))
    for n in order:
        todo = sorted({q[0] for q in nets[n]})
        outs = {q[0]: q[1] for q in nets[n]}
        tree = set(known[n]) if n in known else {todo.pop(0)}
        todo = [q for q in todo if q not in tree]
        while todo:
            path = r.route(n, tree, todo)
            if path is None and n in known and n.startswith("_"):
                raise ValueError(f"No encuentro camino hasta {outs[todo[0]] and nets[n][0][2]}; "
                                 "mueve el componente nuevo o pon una etiqueta a esa red")
            if path is None:
                notes.append(f"La red {n} no cabia cableada: he usado etiquetas")
                for q in ([] if n in known else [min(tree)]) + todo:
                    if q in r.edges.get(n, {}):
                        continue
                    s = stub(n, q, outs[q])
                    labels.append((n, s[0], s[-1]))
                break
            r.add(n, path)
            tree |= set(path)
            todo = [q for q in todo if q not in tree]
    return gnds, labels


def _placer(busy, lines):
    def place(net, segs):
        """Elige el sitio de la etiqueta que menos estorba a textos, simbolos y cables."""
        w, best = 9 * len(net) + 6, None
        for a, b in segs:
            size = abs(b[0] - a[0]) + abs(b[1] - a[1])
            for off in range(G, max(size, 2 * G), G):
                flat = a[1] == b[1]
                x, y = (a[0] + off, a[1]) if flat else (a[0], a[1] + off)
                spots = [(x - w // 2, y - 28), (x - w // 2, y + 10)] if flat else [
                    (x + 10, y - 10), (x - w - 10, y - 10), (x + 10, y + 12), (x + 10, y - 34)]
                for i, (lx, ly) in enumerate(spots):
                    box = (lx - 3, ly, lx + w, ly + 18)
                    hit = lambda o: box[0] < o[2] and o[0] < box[2] and box[1] < o[3] and o[1] < box[3]
                    cost = 50 * sum(hit(o) for o in busy) + 20 * sum(
                        hit((p[0] - 1, p[1] - 1, q[0] + 1, q[1] + 1)) for p, q in lines) + i + (
                        0 if flat else 3) + abs(off - size / 2) / 100
                    if best is None or cost < best[0]:
                        best = (cost, lx, ly, off, (a, b), box)
        busy.append(best[5])
        place.seg = best[4]
        return best[1:4]

    return place


def build(components, label_nets, analyses, plots, title):
    if not components:
        raise ValueError("No hay componentes")
    parts = [Part(c) for c in components]
    low = [p.name.lower() for p in parts]
    if len(set(low)) != len(low):
        raise ValueError("Hay nombres de componente repetidos")
    for i, a in enumerate(parts):
        for b in parts[i + 1:]:
            if a.box[0] < b.box[2] and b.box[0] < a.box[2] and a.box[1] < b.box[3] and b.box[1] < a.box[3]:
                raise ValueError(f"{a.name} y {b.name} se solapan; separalos")
    r = Router(parts)
    nets, notes = {}, []
    for p in parts:
        for k, n in p.nets.items():
            nets.setdefault(n, []).append((p.pins[k], p.out[k], f"{p.name}.{k}"))
    if "gnd" not in nets:
        raise ValueError("Falta la red gnd")
    single = [f"{v[0][2]} ({n})" for n, v in nets.items() if len({q[0] for q in v}) == 1 and len(v) == 1 and n != "gnd"]
    if single:
        notes.append("Pines sin conectar a nada mas: " + ", ".join(single))

    gnds, labels = _connect(r, nets, label_nets, notes)
    wires, tagged, named = [], {n for n, *_ in labels}, {}
    busy = [p.box for p in parts]
    for p in parts:
        tx, ty = p.text()
        busy.append((tx, ty, tx + p.text_w, ty + p.text_h))
    lines = [(a, b) for n in r.edges for a, b in r.segments(n)]

    place = _placer(busy, lines)

    for n in r.edges:
        segs = r.segments(n)
        lab = {}
        for m, a, b in labels:
            if m == n:
                lab[min(a, b), max(a, b)] = 1
        if n != "gnd" and not n.startswith("_") and (n not in tagged or not lab):
            lab[max(segs, key=lambda s: (s[0][1] == s[1][1], abs(s[0][0] - s[1][0]) + abs(s[0][1] - s[1][1])))] = 1
        elif n in tagged and n in nets:             # parte cableada de una red mixta
            lab[segs[0]] = 1
        for s in segs:
            (x1, y1), (x2, y2) = s
            if s in lab:
                lx, ly, off = place(n, segs if n not in tagged and not n.startswith("_") else [s])
                s = place.seg
                named[n, s] = f'"{n}" {lx} {ly} {off} ""'
            wires.append((n, (x1, y1), (x2, y2)))
    wires = [f"<{a[0]} {a[1]} {b[0]} {b[1]} " + named.get((n, (a, b)), '"" 0 0 0 ""') + ">" for n, a, b in wires]
    for n, v in nets.items():
        if len(v) > 1 and n not in r.edges and len({q[0] for q in v}) > 1:
            raise ValueError(f"No se pudo conectar {n}")

    left = min(p.box[0] for p in parts)
    bottom = max(max(p.box[3], p.text()[1] + p.text_h) for p in parts) + 70
    bottom = round(bottom / G) * G
    sims, x = [], round(left / G) * G
    for i, a in enumerate(analyses or []):
        t = {"tran": ".TR", "ac": ".AC", "op": ".DC"}.get(a.get("type"))
        if not t:
            raise ValueError("Tipo de analisis: tran, ac u op")
        cat = [list(q) for q in CATALOG[t]]
        idx = {q[0].lower(): q for q in cat}
        for k, v in a.items():
            if k == "type":
                continue
            k2 = "type" if k == "scale" else k.lower()
            if k2 not in idx or any(c in str(v) for c in '"<>\n\r'):
                raise ValueError(f"Parametro de analisis no valido: {k}. Validos: {[q[0] for q in cat]}, scale")
            idx[k2][1] = str(v)
        name = {".TR": "TR", ".AC": "AC", ".DC": "DC"}[t] + str(i + 1)
        sims.append(f"<{t} {name} 1 {x} {bottom} 0 47 0 0" + "".join(f' "{v}" {d}' for _, v, d in cat) + ">")
        x += 220
    dia = []
    x, y = round(left / G) * G + 280, bottom + 260
    for i, pl in enumerate(plots or []):
        kind = pl.get("analysis", "tran")
        xl = pl.get("xlim")
        ax = f"0 {xl[0]} {(xl[1] - xl[0]) / 5} {xl[1]}" if xl else "1 0 1 1"
        logx = int(kind == "ac")
        dia.append(f'<Rect {x} {y} 380 220 3 #c0c0c0 1 {logx}0 {ax} 1 0 1 1 1 0 1 1 315 0 225 0 0 0 "" "" "">')
        for j, v in enumerate(pl["vectors"]):
            if not re.fullmatch(r"[vi]\([A-Za-z0-9_]+\)", v, re.I):
                raise ValueError(f"Curva no valida: {v}. Usa v(red) o i(fuente)")
            col = ["#0000ff", "#ff0000", "#008000", "#aa00aa"][j % 4]
            dia.append(f'\t<"ngspice/{kind}.{v.lower()}" {col} 0 3 0 0 0>')
        dia.append("  </Rect>")
        x += 480
    top = min(p.box[1] for p in parts)
    txt = []
    if title:
        safe = re.sub(r'[<>"\r\n]', " ", title)
        txt = [f'<Text {round(left / G) * G} {top - 100} 16 #000000 0 "{safe}">']
    return parts, gnds, wires, sims, dia, txt, notes, (left - 60, top - 140, max(x, max(p.box[2] for p in parts) + 160), y + 80)


def check(parts, netlist):
    """Compara las conexiones pedidas con las que ve Qucs-S."""
    lines = {}
    for l in netlist.split(".control")[0].splitlines():
        w = l.split()
        if w and w[0][0] not in "*.+":
            lines[w[0].lower()] = w[1:]
    fwd, back, bad = {"gnd": "0"}, {"0": "gnd"}, []
    for p in parts:
        n = p.name.lower()
        if p.type == "OpAmp":
            w = lines.get("b_" + n)
            m = re.search(r"V\((\S+?),(\S+?)\)", " ".join(w or []))
            got = [w[0], m[1], m[2]] if m else None
            order = ["out", "in+", "in-"]
        else:
            pre = {"IProbe": "v", "NMOS": "m", "PMOS": "m", "NPN": "q", "PNP": "q", "VCVS": "e", "VCCS": "g",
                   "Switch": "s", "Idc": "i"}.get(p.type, p.type[0].lower())
            w = next((lines[k] for k in ((pre + n,) if p.type == "IProbe" else (n, pre + n)) if k in lines), None)
            order = list(p.order)
            got = w[:len(order)] if w else None
        if got is None:
            bad.append(f"{p.name} no aparece en el netlist"); continue
        for k, node in zip(order, got):
            node = "0" if node.lower() in ("0", "gnd") else node.lower()
            net = p.nets[k]
            if fwd.setdefault(net, node) != node or back.setdefault(node, net) != net:
                bad.append(f"{p.name}.{k}: esperaba {net}, Qucs-S ve {node}")
    return bad


class Doc:
    """Esquema abierto: componentes, cables y redes deducidas de la geometria."""

    def __init__(self, d):
        self.raw = d
        body = d["content"].split("\n", 1)[1]
        sec = re.split(r"^</>\n", body, flags=re.M)
        self.wire_lines, self.rest = [l for l in sec[1].splitlines() if l.strip()], sec[2:4]
        self.comps = [dict(c, pins=self.pin_names(c)) for c in d["components"]]
        self.wires = [self.parse(l) for l in self.wire_lines]
        self.net, self.names = self.nets(self.comps, self.wires)

    @staticmethod
    def pin_names(c):
        for t, (m, pins, *_ ) in TYPES.items():
            if m == c["model"] and len(pins) == len(c["ports"]):
                return dict(zip(pins, map(tuple, c["ports"])))
        return {str(i + 1): tuple(p) for i, p in enumerate(c["ports"])}

    @staticmethod
    def parse(l):
        m = re.fullmatch(r'<(-?\d+) (-?\d+) (-?\d+) (-?\d+) "([^"]*)" (-?\d+) (-?\d+) (-?\d+) "([^"]*)"(.*)>', l.strip())
        if not m:
            raise ValueError(f"No entiendo este cable: {l}")
        a, b = (int(m[1]), int(m[2])), (int(m[3]), int(m[4]))
        return dict(a=a, b=b, name=m[5], lx=int(m[6]), ly=int(m[7]), off=int(m[8]), init=m[9], tail=m[10])

    @staticmethod
    def emit(w):
        lab = f'"{w["name"]}" {w["lx"]} {w["ly"]} {w["off"]} "{w["init"]}"' if w["name"] else '"" 0 0 0 ""'
        return "<%d %d %d %d " % (*w["a"], *w["b"]) + lab + w["tail"] + ">"

    @staticmethod
    def nets(comps, wires):
        """punto -> nombre de red. Las redes sin etiqueta se llaman _x1, _x2..."""
        up = {}

        def find(p):
            up.setdefault(p, p)
            while up[p] != p:
                up[p] = up[up[p]]
                p = up[p]
            return p
        for w in wires:
            up[find(w["a"])] = find(w["b"])
            if w["name"]:
                up[find(("label", w["name"].lower()))] = find(w["a"])
        pts = {q for w in wires for q in (w["a"], w["b"])}
        for c in comps:
            for q in c["pins"].values():
                pts.add(q); find(q)
                if c["model"] == "GND":
                    up[find(("label", "gnd"))] = find(q)
        title = {}
        for w in wires:
            if w["name"]:
                title.setdefault(find(w["a"]), w["name"])
        title[find(("label", "gnd"))] = "gnd"
        net = {}
        for q in sorted(pts):
            k = find(q)
            net[q] = title.setdefault(k, f"_x{len(title)}")
        return net, set(title.values())

    def pinmap(self):
        return {(c["name"], k): self.net[q] for c in self.comps if c["model"] != "GND" for k, q in c["pins"].items()}


class Fixed:
    """Componente ya dibujado, visto como obstaculo por el router."""

    def __init__(self, c, net):
        self.name, self.box, self._t = c["name"], tuple(c["box"]), tuple(c["text"])
        shown = [p for p in c["props"] if p[2]]
        self.text_w = 0 if c["model"] == "GND" else 9 * max([len(c["name"])] + [len(p[0]) + len(p[1]) + 1 for p in shown])
        self.text_h = 0 if c["model"] == "GND" else 14 * (1 + len(shown))
        self.pins = c["pins"]
        self.nets = {k: net[q] for k, q in self.pins.items()}

    def text(self):
        return self._t


def edit_text(doc, add, remove, set_props, label_nets):
    """Devuelve (contenido nuevo, piezas nuevas, notas) sin tocar nada."""
    notes, by = [], {c["name"]: c for c in doc.comps if c["model"] != "GND"}
    for n in list(remove) + list(set_props):
        if n not in by:
            raise ValueError(f"No existe el componente {n}. Hay: {', '.join(by)}")
    before = doc.pinmap()

    def resolve(ref):
        if not ref.startswith("@"):
            return "gnd" if ref.lower() == "gnd" else next((x for x in doc.names if x.lower() == ref.lower()), ref)
        n, _, k = ref[1:].partition(".")
        if n not in by or k not in by[n]["pins"]:
            raise ValueError(f"No existe el pin {ref[1:]}. Pines de {n}: {list(by[n]['pins']) if n in by else '?'}")
        return doc.net[by[n]["pins"][k]]

    # propiedades
    for n, new in set_props.items():
        c = by[n]
        names = [p[0].lower() for p in c["props"]]
        spans = [m.span(1) for m in re.finditer(r'"([^"]*)" [01](?=[ >])', c["line"])]
        if len(spans) != len(names):
            raise ValueError(f"{n}: no puedo editar sus propiedades con seguridad")
        for k, v in sorted(new.items(), key=lambda q: -names.index(q[0].lower()) if q[0].lower() in names else 0):
            if k.lower() not in names:
                raise ValueError(f"{n}: propiedad desconocida {k}. Validas: {[p[0] for p in c['props']]}")
            if any(q in str(v) for q in '"<>\n\r'):
                raise ValueError(f"{n}: valor no valido en {k}")
            a, b = spans[names.index(k.lower())]
            c["line"] = c["line"][:a] + str(v) + c["line"][b:]

    # borrado: se quitan tambien los cables que se quedan colgando por ello
    comps = [c for c in doc.comps if c["name"] not in remove or c["model"] == "GND"]
    wires = [dict(w) for w in doc.wires]

    def loose(cs, ws):
        used = {}
        for q in [q for c in cs for q in c["pins"].values()] + [q for w in ws for q in {w["a"], w["b"]}]:
            used[q] = used.get(q, 0) + 1
        return {q for w in ws if w["a"] != w["b"] and not w["name"] for q in (w["a"], w["b"]) if used[q] == 1}
    if remove and not add:
        old = loose(doc.comps, doc.wires)
        while True:
            bad = loose(comps, wires) - old
            keep = [w for w in wires if w["name"] or not ({w["a"], w["b"]} & bad)]
            if len(keep) == len(wires):
                break
            wires = keep
        used = {q for w in wires for q in (w["a"], w["b"])} | {q for c in comps if c["model"] != "GND" for q in c["pins"].values()}
        comps = [c for c in comps if c["model"] != "GND" or used & set(c["pins"].values())]

    # componentes nuevos
    parts, gnds, new_wires = [], [], []
    if add:
        taken = {c["name"].lower() for c in comps}
        for d in add:
            p = Part({**d, "pins": {k: resolve(str(v)) for k, v in d["pins"].items()}})
            if p.name.lower() in taken:
                raise ValueError(f"Ya existe {p.name}")
            taken.add(p.name.lower()); parts.append(p)
        olds = [Fixed(c, doc.net) for c in comps]
        areas = [(o.name or "GND", o.box) for o in olds] + [("una grafica", tuple(b)) for b in doc.raw["diagrams"]]
        for i, p in enumerate(parts):
            for n, b in areas + [(q.name, q.box) for q in parts[i + 1:]]:
                if p.box[0] < b[2] and b[0] < p.box[2] and p.box[1] < b[3] and b[1] < p.box[3]:
                    raise ValueError(f"{p.name} se solapa con {n}; elige otra posicion")
        r = Router(olds + parts)
        grid = lambda q: q[0] % G == 0 and q[1] % G == 0
        for w in wires:
            a, b, n = w["a"], w["b"], doc.net[w["a"]]
            r.fixed |= {a, b}
            if a == b:
                continue
            if not grid(a) or not grid(b):
                for x in range(a[0] // G * G, b[0] + G, G):
                    for y in range(a[1] // G * G, b[1] + G, G):
                        r.block.add((x, y))
                continue
            sx, sy = (b[0] > a[0]) - (b[0] < a[0]), (b[1] > a[1]) - (b[1] < a[1])
            k = max(abs(b[0] - a[0]), abs(b[1] - a[1])) // G
            path = [(a[0] + sx * G * i, a[1] + sy * G * i) for i in range(k + 1)]
            for q in path:
                if any(q in p.pins.values() for p in parts) and all(p.nets[k2] != n for p in parts for k2, v in p.pins.items() if v == q):
                    raise ValueError(f"Un pin nuevo cae sobre un cable de otra red en {q}; elige otra posicion")
                if any(p.box[0] < q[0] < p.box[2] and p.box[1] < q[1] < p.box[3] for p in parts):
                    raise ValueError(f"Un componente nuevo tapa un cable en {q}; elige otra posicion")
            r.add(n, path)
        for b in doc.raw["diagrams"]:
            for x in range(b[0] // G * G, b[2] + 1, G):
                for y in range(b[1] // G * G, b[3] + 1, G):
                    r.block.add((x, y))
        xs = [q[0] for q in r.owner]; ys = [q[1] for q in r.owner]
        if xs:
            r.lim = (min(r.lim[0], min(xs) - 200) // G * G, min(r.lim[1], min(ys) - 200) // G * G,
                     max(r.lim[2], max(xs) + 200), max(r.lim[3], max(ys) + 200))
        old_edges = {n: {a: set(b) for a, b in e.items()} for n, e in r.edges.items()}
        nets, known = {}, {}
        for p in parts:
            for k, n in p.nets.items():
                nets.setdefault(n, []).append((p.pins[k], p.out[k], f"{p.name}.{k}"))
        for n in nets:
            if n in doc.names and n != "gnd":
                start = {q for q in r.edges.get(n, {})} | {q for q, m in doc.net.items() if m == n and grid(q)}
                if not start:
                    raise ValueError(f"No puedo llegar a la red {n}: esta fuera de la rejilla")
                known[n] = start
        for n in label_nets:
            if n not in nets or n.startswith("_"):
                raise ValueError(f"label_nets: {n} no es una red con nombre de los componentes nuevos")
        gnds, labels = _connect(r, nets, list(label_nets), notes, known)
        # los cables existentes se parten donde nace una rama nueva
        cut = []
        for w in wires:
            n, a, b = doc.net[w["a"]], w["a"], w["b"]
            mid = sorted(q for q in r.edges.get(n, {}) if q not in (a, b) and (
                a[0] == b[0] == q[0] and a[1] < q[1] < b[1] or a[1] == b[1] == q[1] and a[0] < q[0] < b[0])
                and r.edges[n][q] != old_edges.get(n, {}).get(q)) if grid(a) and grid(b) else []
            ends, at = [a, *mid, b], 0
            for i, (p, q) in enumerate(zip(ends, ends[1:])):
                size = abs(q[0] - p[0]) + abs(q[1] - p[1])
                has = w["name"] and at <= w["off"] and (w["off"] < at + size or i == len(ends) - 2)
                cut.append({**w, "a": p, "b": q, **({"off": w["off"] - at} if has else {"name": "", "init": ""})})
                at += size
            if a == b:
                cut.append(w)
            r.fixed |= set(mid)
        wires = [w for i, w in enumerate(cut) if w["a"] != w["b"] or w not in cut[:i]]
        busy = [o.box for o in olds + parts]
        for o in olds + parts:
            tx, ty = o.text()
            busy.append((tx, ty, tx + o.text_w, ty + o.text_h))
        busy += [(w["lx"], w["ly"], w["lx"] + 9 * len(w["name"]), w["ly"] + 18) for w in wires if w["name"]]
        lines = [s for n in r.edges for s in r.segments(n)]
        place = _placer(busy, lines)
        tagged = {(m, min(a, b), max(a, b)) for m, a, b in labels}
        for n in r.edges:
            had = old_edges.get(n, {})
            segs = [(p, q) for p, q in r.segments(n)
                    if (p[0] + G * (q[0] > p[0]), p[1] + G * (q[1] > p[1])) not in had.get(p, ())]
            want = [s for s in segs if (n, *s) in tagged]
            if segs and not want and n != "gnd" and not n.startswith("_") and n not in doc.names:
                want = [max(segs, key=lambda s: (s[0][1] == s[1][1], abs(s[0][0] - s[1][0]) + abs(s[0][1] - s[1][1])))]
            for s in segs:
                w = dict(a=s[0], b=s[1], name="", lx=0, ly=0, off=0, init="", tail="")
                if s in want:
                    w["lx"], w["ly"], w["off"] = place(n, [s])
                    w["name"] = n
                new_wires.append(w)

    lines = [c["line"] for c in comps] + gnds + [p.line() for p in parts]
    content = "\n".join(["* "] + lines + ["</>"] + [Doc.emit(w) for w in wires + new_wires] + ["</>"]) + "\n"
    content += doc.rest[0] + "</>\n" + doc.rest[1] + "</>\n"

    # comprobacion: lo que ya habia sigue conectado igual y lo nuevo va donde se pidio
    ground = [{"name": "*", "model": "GND", "pins": {"1": tuple(map(int, g.split()[3:5]))}} for g in gnds]
    after_comps = comps + ground + [{"name": p.name, "model": p.model, "pins": p.pins} for p in parts]
    net, _ = Doc.nets(after_comps, wires + new_wires)
    fwd, back = {}, {}
    pairs = [(before[c["name"], k], net[q], f"{c['name']}.{k}") for c in comps if c["model"] != "GND" for k, q in c["pins"].items()]
    pairs += [(p.nets[k], net[q], f"{p.name}.{k}") for p in parts for k, q in p.pins.items()]
    for want, got, who in pairs:
        if fwd.setdefault(want, got) != got or back.setdefault(got, want) != want:
            raise RuntimeError(f"La edicion alteraria las conexiones en {who}; no he cambiado nada")
    return content, parts, notes
