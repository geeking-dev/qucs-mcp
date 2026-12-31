# SPDX-License-Identifier: GPL-2.0-or-later
"""Herramientas que ve Claude."""
import inspect
import json
import os
import re
import shutil
import subprocess
import tempfile
import types
import typing
from pathlib import Path

import qucs
import results
from catalog import CATALOG, TYPES
from circuit import Doc, build, check, edit_text

INSTRUCTIONS = (
    "Crea, edita y simula circuitos en la ventana de Qucs-S que el usuario tiene abierta. "
    "Para un circuito nuevo: list_components, create_circuit (se abre solo en Qucs-S), render_schematic para revisar "
    "el dibujo, simulate y measure. Compara siempre lo medido con el objetivo y corrige antes de darlo por bueno. "
    "Di que modelos son ideales. Si el usuario habla del esquema que tiene abierto, usa live_read y live_edit; para "
    "simularlo, live_copy y despues simulate y measure sobre la copia.")

TOOLS = {}
CONF = {}
SIBLINGS = {".sch", ".lib", ".cir", ".ckt", ".inc", ".mod", ".sp", ".s1p", ".s2p", ".va"}


def configure(**conf):
    CONF.update(conf)


# ---------------------------------------------------------------- registro
def _json_type(t):
    origin, args = typing.get_origin(t), typing.get_args(t)
    if origin in (typing.Union, types.UnionType):
        return _json_type(next(a for a in args if a is not type(None)))
    if origin is list:
        return {"type": "array", "items": _json_type(args[0])}
    if t is dict or origin is dict:
        return {"type": "object"}
    return {"type": {str: "string", int: "integer", float: "number", bool: "boolean"}[t]}


class Tool:
    def __init__(self, f, title, read_only, destructive):
        self.f, self.name = f, f.__name__
        self.params = inspect.signature(f).parameters
        self.input = {"type": "object",
                      "properties": {n: _json_type(p.annotation) for n, p in self.params.items()},
                      "required": [n for n, p in self.params.items() if p.default is p.empty],
                      "additionalProperties": False}
        self.about = {"title": title, "readOnlyHint": read_only, "destructiveHint": destructive, "openWorldHint": False}

    def schema(self):
        return {"name": self.name, "description": inspect.getdoc(self.f), "inputSchema": self.input, "annotations": self.about}

    def run(self, args):
        kinds = {"string": str, "integer": int, "number": (int, float), "boolean": bool, "array": list, "object": dict}
        extra = set(args) - set(self.params)
        missing = [n for n in self.input["required"] if n not in args]
        if extra or missing:
            raise ValueError(f"Argumentos desconocidos: {sorted(extra)}; faltan: {missing}")
        for n, v in args.items():
            t = self.input["properties"][n]["type"]
            if v is None and self.params[n].default is None:
                continue
            if not isinstance(v, kinds[t]) or isinstance(v, bool) and t != "boolean":
                raise ValueError(f"{n} debe ser de tipo {t}")
        try:
            return self.f(**args)
        except KeyError as e:
            raise ValueError(f"Falta el campo {e}") from e


def tool(title, read_only=False, destructive=False):
    def register(f):
        TOOLS[f.__name__] = Tool(f, title, read_only, destructive)
        return f
    return register


# ---------------------------------------------------------------- archivos y programas
def _path(name, exists=False) -> Path:
    work = CONF["work"].resolve()
    work.mkdir(parents=True, exist_ok=True)
    p = (work / name).resolve()
    if not p.is_relative_to(work):
        raise ValueError(f"Ruta fuera de la carpeta de trabajo {work}")
    if p.suffix != ".sch":
        raise ValueError("El archivo debe terminar en .sch")
    if exists and not p.is_file():
        raise ValueError(f"No existe {p}")
    return p


def _hidden():
    """En Windows evita que parpadee una consola."""
    return {"creationflags": subprocess.CREATE_NO_WINDOW} if os.name == "nt" else {}


def _qucs(*args, timeout=90):
    """Usa el mismo ejecutable que esta abierto, por linea de comandos."""
    r = subprocess.run([CONF["qucs_bin"], *map(str, args)], capture_output=True, timeout=timeout,
                       stdin=subprocess.DEVNULL, **_hidden())
    text = r.stderr.decode(errors="replace")
    err = [l for l in text.splitlines() if l.startswith("Error")]
    if r.returncode or err:
        raise RuntimeError("Qucs-S ha fallado: " + ("; ".join(err) or text[-800:]))


def _netlist(sch: Path) -> str:
    with tempfile.TemporaryDirectory() as t:
        out = Path(t) / "n.cir"
        _qucs("-n", "--ngspice", "-i", sch, "-o", out)
        s = out.read_text(encoding="utf-8", errors="replace")
    if len([l for l in s.splitlines() if l.strip()]) < 3:
        raise RuntimeError("Qucs-S ha devuelto un netlist vacio")
    return s


def _copy_siblings(origin, target):
    """Los subcircuitos y bibliotecas se buscan junto al esquema."""
    if not origin:
        return
    for o in Path(origin).parent.iterdir():
        if o.suffix.lower() in SIBLINGS and o.is_file() and o.stat().st_size < 2_000_000:
            shutil.copy(o, target)


# ---------------------------------------------------------------- circuitos en archivo
@tool("Tipos de componente", read_only=True)
def list_components(type: str = "") -> str:
    """Tipos de componente, pines y propiedades. Sin argumento, resumen; con un tipo, todas sus propiedades.

    Coordenadas en pixeles, multiplos de 10, con y hacia abajo. rot gira 90 grados antihorarios por unidad.
    """
    if type:
        if type not in TYPES:
            raise ValueError(f"Tipos: {', '.join(TYPES)}")
        return json.dumps({r[0]: r[1] for r in CATALOG[TYPES[type][0]]}, ensure_ascii=False)
    out = []
    for t, (m, pins, *_) in TYPES.items():
        props = [r[0] for r in CATALOG[m]][:7]
        out.append(f"{t}: pines sin girar {pins}; propiedades {props}")
    return "\n".join(out) + (
        "\nLas fuentes usan rot=1 por defecto (+ arriba). R, C, L con rot=1: pin 2 arriba, pin 1 abajo."
        "\nD con rot=1: anodo arriba; rot=3: catodo arriba. La red gnd coloca el simbolo de masa sola."
        "\nOpAmp es ideal: ganancia G y salida limitada a +-Umax, referida a masa.")


@tool("Crear circuito")
def create_circuit(file: str, components: list[dict], analyses: list[dict] | None = None,
                   plots: list[dict] | None = None, label_nets: list[str] | None = None,
                   title: str = "", overwrite: bool = False, show: bool = True) -> str:
    """Crea un esquema .sch de Qucs-S, lo cablea y comprueba las conexiones con el propio Qucs-S.

    components: {"name":"R1","type":"R","at":[200,100],"rot":0,"mirror":false,
                 "pins":{"1":"in","2":"out"},"props":{"R":"10k"}}
      at es el centro. Deja al menos 100 px entre componentes. Une pines dandoles la misma red.
      Las redes que empiezan por _ no llevan etiqueta. Hace falta una red gnd.
    label_nets: redes que se unen por etiqueta en vez de con cables (alimentaciones, senales lejanas).
    analyses: {"type":"tran","Stop":"5 ms","Points":"2001","MaxStep":"1 us"},
              {"type":"ac","scale":"log","Start":"10 Hz","Stop":"1 MHz","Points":"201"}, {"type":"op"}
    plots: {"analysis":"tran","vectors":["v(out)"],"xlim":[0,0.005]}
    show: lo abre en la ventana de Qucs-S.
    """
    sch = _path(file)
    if sch.exists() and not overwrite:
        raise ValueError(f"{sch.name} ya existe. Usa overwrite=true (se guarda copia .bak).")
    parts, gnds, wires, sims, dia, txt, notes, view = build(components, label_nets or [], analyses, plots, title)
    base = sch.stem
    text = "\n".join([
        f"<Qucs Schematic {CONF['version']}>", "<Properties>",
        f"  <View={view[0]},{view[1]},{view[2]},{view[3]},1,0,0>", "  <Grid=10,10,1>",
        f"  <DataSet={base}.dat>", f"  <DataDisplay={base}.dpl>", "  <OpenDisplay=0>",
        f"  <Script={base}.m>", "  <RunScript=0>", "  <showFrame=0>", "  <FrameText0=Title>",
        "  <FrameText1=Drawn By:>", "  <FrameText2=Date:>", "  <FrameText3=Revision:>", "</Properties>",
        "<Symbol>", "</Symbol>", "<Components>", *("  " + l for l in gnds + [p.line() for p in parts] + sims),
        "</Components>", "<Wires>", *("  " + w for w in wires), "</Wires>", "<Diagrams>",
        *("  " + d if d.startswith("<Rect") else d for d in dia), "</Diagrams>", "<Paintings>",
        *("  " + t for t in txt), "</Paintings>", ""])
    tmp = sch.with_name(f".{base}.tmp.sch")
    try:
        tmp.write_text(text, encoding="utf-8")
        bad = check(parts, _netlist(tmp))
        if bad:
            raise RuntimeError("Las conexiones no coinciden, no he guardado el esquema: " + "; ".join(bad[:8]))
        if sch.exists():
            shutil.copy2(sch, sch.with_suffix(".sch.bak"))
        os.replace(tmp, sch)
    finally:
        tmp.unlink(missing_ok=True)
    return f"Guardado {sch}. {len(parts)} componentes, conexiones verificadas con Qucs-S. " + " ".join(notes) + (
        _open(sch) if show else "")


def _open(sch):
    try:
        qucs.call("document.open", path=str(sch))
        return " Abierto en la ventana de Qucs-S."
    except qucs.QucsError as e:
        return f" No se ha podido mostrar en la ventana: {e}"


@tool("Netlist", read_only=True)
def get_netlist(file: str) -> str:
    """Netlist de ngspice de un .sch, generado por Qucs-S."""
    return _netlist(_path(file, True))


@tool("Leer archivo .sch", read_only=True)
def read_schematic(file: str) -> str:
    """Texto del archivo .sch."""
    return _path(file, True).read_text(encoding="utf-8", errors="replace")[:60000]


@tool("Imagen del esquema", read_only=True)
def render_schematic(file: str) -> bytes:
    """Imagen PNG del esquema dibujada por Qucs-S."""
    sch = _path(file, True)
    with tempfile.TemporaryDirectory() as t:
        out = Path(t) / "s.png"
        _qucs("-p", "-i", sch, "-o", out)
        return out.read_bytes()


@tool("Simular")
def simulate(file: str, timeout_s: int = 180) -> str:
    """Simula el .sch con ngspice y guarda los resultados para measure.

    Solo ejecuta los analisis tran, ac, op y dc; ignora cualquier otra orden del esquema.
    """
    sch = _path(file, True)
    net = _netlist(sch)
    head, _, rest = net.partition(".control")
    cmds = [l.strip() for l in rest.splitlines() if re.match(r"\s*(tran|ac|op|dc)\b[^;`$|&<>]*$", l, re.I)]
    if not cmds:
        raise ValueError("El esquema no tiene ningun analisis tran, ac, op o dc")
    d = sch.with_suffix(".results")
    d.mkdir(exist_ok=True)
    for f in d.glob("*.raw"):
        f.unlink()
    ctl, kinds = ["set filetype=binary"], []
    for c in cmds:
        k = c.split()[0].lower()
        if k in kinds:
            continue
        kinds.append(k)
        ctl += [c, f"write {k}.raw all"]
    (d / "sim.cir").write_text(head + ".control\n" + "\n".join(ctl) + "\nquit\n.endc\n.end\n", encoding="utf-8")
    try:
        r = subprocess.run([CONF["ngspice"], "-b", "sim.cir"], cwd=d, capture_output=True,
                           timeout=max(5, min(timeout_s, 1800)), stdin=subprocess.DEVNULL, **_hidden())
    except FileNotFoundError:
        raise RuntimeError("No encuentro ngspice. Revisa su ruta en Simulation > Simulators Settings.") from None
    except subprocess.TimeoutExpired:
        raise RuntimeError(f"ngspice ha superado {timeout_s} s. Reduce Stop o aumenta MaxStep.") from None
    log = (r.stdout + r.stderr).decode(errors="replace")
    (d / "ngspice.log").write_text(log, encoding="utf-8")
    warn = [l.strip() for l in log.splitlines() if re.search(r"error|warning|singular|too small|abort", l, re.I)][:12]
    out = []
    for k in kinds:
        f = d / f"{k}.raw"
        if not f.is_file():
            out.append(f"{k}: SIN RESULTADOS")
            continue
        p = results.read_raw(f)[0]
        first = next(iter(p.values()))
        span = f", hasta {abs(first[-1]):.6g}" if k in ("tran", "ac") else ""
        out.append(f"{k}: {len(first)} puntos{span}; vectores: {', '.join(p)}")
        if k == "tran":
            want = re.split(r"\s+", next(c for c in cmds if c.lower().startswith("tran")))[2]
            try:
                if first[-1] < 0.999 * float(want):
                    out.append(f"ATENCION: el transitorio se detuvo antes de {want} s")
            except ValueError:
                pass
    return "\n".join(out + (["Avisos: " + " | ".join(warn)] if warn else ["Sin avisos de ngspice."]))


def _load(sch, analysis):
    f = sch.with_suffix(".results") / f"{analysis}.raw"
    if analysis not in ("tran", "ac", "op", "dc") or not f.is_file():
        raise ValueError(f"No hay resultados de {analysis}. Ejecuta antes simulate.")
    if f.stat().st_mtime < sch.stat().st_mtime:
        raise ValueError("El esquema ha cambiado desde la ultima simulacion. Ejecuta simulate.")
    return results.read_raw(f)[0]


@tool("Medir resultados", read_only=True)
def measure(file: str, expr: str, analysis: str = "tran", start: float | None = None, stop: float | None = None,
            fundamental: float | None = None, harmonics: int = 9, at: list[float] | None = None) -> str:
    """Mide sobre la ultima simulacion. expr admite v(red), i(fuente o bobina) y + - * /.

    tran: media, eficaz, minimo y maximo entre start y stop (s). Potencia media: expr "v(out)*v(out)/8", campo avg.
    Con fundamental (Hz) calcula tambien la THD sobre un numero entero de periodos.
    ac: modulo en dB y fase en las frecuencias at (Hz); sin at, maximo y frecuencia de -3 dB.
    """
    vec = _load(_path(file, True), analysis)
    if analysis == "ac":
        return results.measure_ac(vec, expr, at)
    if analysis == "tran":
        return results.measure_tran(vec, expr, start, stop, fundamental, harmonics)
    value = results.evaluate(expr, vec)[0]
    return json.dumps({"value": value.real if isinstance(value, complex) else value})


# ---------------------------------------------------------------- ventana abierta
def _as_file(content, view="-100,-100,1500,1000"):
    body = content.split("\n", 1)[1]
    c, w, d, p = (re.split(r"^</>\n", body, flags=re.M) + [""] * 4)[:4]
    return (f"<Qucs Schematic {CONF['version']}>\n<Properties>\n  <View={view},1,0,0>\n  <Grid=10,10,1>\n  <DataSet=live.dat>\n"
            "  <DataDisplay=live.dpl>\n  <OpenDisplay=0>\n</Properties>\n<Symbol>\n</Symbol>\n"
            f"<Components>\n{c}</Components>\n<Wires>\n{w}</Wires>\n<Diagrams>\n{d}</Diagrams>\n<Paintings>\n{p}</Paintings>\n")


def _describe(d):
    doc = Doc(d)
    out = [f"Archivo: {d['path'] or 'sin guardar'}" + (" (con cambios sin guardar)" if d["changed"] else "")]
    for c in doc.comps:
        if c["model"] == "GND":
            continue
        t = next((t for t, v in TYPES.items() if v[0] == c["model"]), c["model"])
        props = ", ".join(f"{p[0]}={p[1]}" for p in c["props"] if p[2])
        x, y = (c["box"][0] + c["box"][2]) // 2, (c["box"][1] + c["box"][3]) // 2
        out.append(f"{'* ' if c['selected'] else ''}{c['name']} [{t}] centro ({x},{y}) caja {c['box']}: "
                   + ", ".join(f"{k}={doc.net[q]}" for k, q in c["pins"].items()) + (f"; {props}" if props else "")
                   + ("" if c["active"] else "; DESACTIVADO"))
    if doc.raw["diagrams"]:
        out.append(f"Graficas en {doc.raw['diagrams']}")
    out.append("* = seleccionado por el usuario. Las redes _xN no tienen nombre: refierete a ellas con @componente.pin")
    return "\n".join(out)


@tool("Leer el esquema abierto", read_only=True)
def live_read() -> str:
    """Lee el esquema abierto ahora mismo en Qucs-S, incluidos los cambios sin guardar y la seleccion del usuario."""
    return _describe(qucs.call("schematic.get"))


@tool("Editar el esquema abierto", destructive=True)
def live_edit(add: list[dict] | None = None, remove: list[str] | None = None,
              set_props: dict[str, dict] | None = None, label_nets: list[str] | None = None) -> str:
    """Modifica el esquema abierto en Qucs-S. Se ve al momento y es un solo paso de deshacer. No guarda el archivo.

    add: componentes con el mismo formato que create_circuit. En pins, el nombre de una red existente se une a ella,
      "@R1.2" es la red a la que va el pin 2 de R1, y un nombre nuevo crea una red. Usa live_read para elegir sitio libre.
    remove: nombres de componentes que se borran, con los cables que queden sueltos.
    set_props: {"R1": {"R": "4.7k"}}
    label_nets: redes con nombre que se unen por etiqueta en vez de con cables.
    Si se borra y se anade a la vez, los cables de lo borrado se conservan para lo nuevo.
    """
    if not (add or remove or set_props):
        raise ValueError("No hay ningun cambio que hacer")
    d = qucs.call("schematic.get")
    content, parts, notes = edit_text(Doc(d), add or [], remove or [], set_props or {}, label_nets or [])
    with tempfile.TemporaryDirectory() as t:            # segunda comprobacion, con el propio Qucs-S
        f = Path(t) / "zz_live_check.sch"
        _copy_siblings(d["path"], t)
        f.write_text(_as_file(content), encoding="utf-8")
        if parts:
            bad = check(parts, _netlist(f))
            if bad:
                raise RuntimeError("Qucs-S no ve las conexiones pedidas, no he cambiado nada: " + "; ".join(bad[:6]))
    new = qucs.call("schematic.apply", revision=d["revision"], content=content)
    return "Cambio aplicado en Qucs-S, sin guardar. " + " ".join(notes) + "\n" + _describe(new)


@tool("Copiar el esquema abierto")
def live_copy(file: str) -> str:
    """Copia el esquema abierto, tal como esta en pantalla, a un .sch de la carpeta de trabajo.

    Sirve para usar despues render_schematic, simulate y measure sin tocar el archivo del usuario.
    """
    sch = _path(file)
    d = qucs.call("schematic.get")
    if d["path"] and Path(d["path"]).resolve() == sch:
        raise ValueError("Ese es el archivo del usuario; elige otro nombre para la copia")
    if sch.exists():
        shutil.copy2(sch, sch.with_suffix(".sch.bak"))
    sch.write_text(_as_file(d["content"]), encoding="utf-8")
    return f"Copia en {sch}"


@tool("Abrir en Qucs-S")
def live_open(file: str) -> str:
    """Abre en la ventana de Qucs-S un .sch de la carpeta de trabajo, por ejemplo uno de create_circuit."""
    qucs.call("document.open", path=str(_path(file, True)))
    return "Abierto en Qucs-S"
