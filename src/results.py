# SPDX-License-Identifier: GPL-2.0-or-later
"""Lectura de los resultados de ngspice y medidas, solo con la biblioteca estandar."""
import array
import ast
import cmath
import json
import math
import operator
import re
import sys
from bisect import bisect_left
from pathlib import Path


def read_raw(path):
    """Archivo .raw binario -> lista de {vector: valores}."""
    data, plots, pos = Path(path).read_bytes(), [], 0
    while (i := data.find(b"Binary:\n", pos)) >= 0:
        head = data[pos:i].decode(errors="replace")
        nv = int(re.search(r"No\. Variables:\s*(\d+)", head)[1])
        points = int(re.search(r"No\. Points:\s*(\d+)", head)[1])
        cplx = "complex" in re.search(r"Flags:(.*)", head)[1]
        names = [l.split()[1].lower() for l in head.split("Variables:")[-1].splitlines() if len(l.split()) >= 3]
        i += 8
        size = nv * points * (16 if cplx else 8)
        a = array.array("d", data[i:i + size])
        if sys.byteorder == "big":
            a.byteswap()
        if cplx:
            plots.append({n: [complex(x, y) for x, y in zip(a[2 * k::2 * nv], a[2 * k + 1::2 * nv])]
                          for k, n in enumerate(names)})
        else:
            plots.append({n: a[k::nv] for k, n in enumerate(names)})
        pos = i + size
    return plots


def evaluate(expr, vec):
    """Expresion con v(red), i(fuente), numeros y + - * /, punto a punto."""
    names = {}

    def sub(m):
        k = f"{m[1].lower()}({m[2].lower()})"
        n = f"x{len(names)}_"
        if m[2].lower() in ("0", "gnd"):
            names[n] = 0.0
        elif k in vec:
            names[n] = vec[k]
        else:
            raise ValueError(f"No existe {k}. Disponibles: {', '.join(sorted(vec))}")
        return n
    text = re.sub(r"\b([viVI])\(\s*([^()\s]+)\s*\)", sub, expr)
    ops = {ast.Add: operator.add, ast.Sub: operator.sub, ast.Mult: operator.mul, ast.Div: operator.truediv}
    num = (int, float)

    def go(n):
        if isinstance(n, ast.BinOp) and type(n.op) in ops:
            f, a, b = ops[type(n.op)], go(n.left), go(n.right)
            if isinstance(a, num) and isinstance(b, num):
                return f(a, b)
            if isinstance(a, num):
                return [f(a, y) for y in b]
            if isinstance(b, num):
                return [f(x, b) for x in a]
            return [f(x, y) for x, y in zip(a, b)]
        if isinstance(n, ast.UnaryOp) and isinstance(n.op, ast.USub):
            a = go(n.operand)
            return -a if isinstance(a, num) else [-x for x in a]
        if isinstance(n, ast.Constant) and isinstance(n.value, num):
            return float(n.value)
        if isinstance(n, ast.Name) and n.id in names:
            return names[n.id]
        raise ValueError("Expresion no admitida: usa v(red), i(fuente), numeros y + - * /")
    try:
        tree = ast.parse(text, mode="eval").body
    except SyntaxError:
        raise ValueError("Expresion no valida") from None
    try:
        r = go(tree)
    except ZeroDivisionError:
        raise ValueError("La expresion divide por cero en algun punto") from None
    return [r] * len(next(iter(vec.values()))) if isinstance(r, num) else r


def interp(x, xs, ys):
    if x <= xs[0]:
        return ys[0]
    if x >= xs[-1]:
        return ys[-1]
    k = bisect_left(xs, x)
    x0, x1 = xs[k - 1], xs[k]
    return ys[k] if x1 == x0 else ys[k - 1] + (ys[k] - ys[k - 1]) * (x - x0) / (x1 - x0)


def measure_ac(vec, expr, at):
    f = [abs(v) for v in next(iter(vec.values()))]
    y = [complex(v) for v in evaluate(expr, vec)]
    lf = [math.log10(max(v, 1e-300)) for v in f]
    db = [20 * math.log10(max(abs(v), 1e-300)) for v in y]
    ph, last = [], None
    for v in y:
        p = math.degrees(cmath.phase(v))
        if last is not None:
            p += 360 * round((last - p) / 360)
        ph.append(p)
        last = p
    if at:
        return json.dumps([{"f": q, "dB": round(interp(math.log10(q), lf, db), 3),
                            "fase": round(interp(math.log10(q), lf, ph), 2)} for q in at])
    i = max(range(len(db)), key=db.__getitem__)
    j = next((k for k in range(i, len(db)) if db[k] < db[i] - 3.0103), None)
    f3 = None if j is None else 10 ** interp(3.0103, [db[i] - db[j - 1], db[i] - db[j]], lf[j - 1:j + 1])
    return json.dumps({"max_dB": db[i], "f_max": f[i], "f_-3dB_superior": f3})


def measure_tran(vec, expr, start, stop, fundamental, harmonics):
    x, y = next(iter(vec.values())), evaluate(expr, vec)
    a, b = x[0] if start is None else start, x[-1] if stop is None else stop
    if not x[0] <= a < b <= x[-1] * (1 + 1e-9):
        raise ValueError(f"Intervalo fuera de la simulacion: {x[0]} a {x[-1]} s")
    b = min(b, x[-1])
    if fundamental:
        n = int((b - a) * fundamental + 1e-6)
        if n < 1:
            raise ValueError("El intervalo no contiene un periodo completo")
        a = b - n / fundamental
    k0, k1 = bisect_left(x, a), bisect_left(x, b)
    if k0 < len(x) and x[k0] == a:
        k0 += 1
    t = [a, *x[k0:k1], b]
    s = [interp(a, x, y), *y[k0:k1], interp(b, x, y)]
    # peso de cada punto en la regla del trapecio
    w = [t[1] - t[0]] + [q - p for p, q in zip(t, t[2:])] + [t[-1] - t[-2]]
    k = 0.5 / (b - a)

    def mean(v):
        return k * math.fsum(p * q for p, q in zip(v, w))
    r = {"avg": mean(s), "rms": mean(v * v for v in s) ** 0.5, "min": min(s), "max": max(s), "desde": a, "hasta": b}
    if fundamental:
        amp, sw = [], [p * q for p, q in zip(s, w)]
        for h in range(1, max(2, min(harmonics, 50)) + 1):
            o = 2 * math.pi * h * fundamental
            c = math.fsum(v * math.cos(o * q) for v, q in zip(sw, t))
            d = math.fsum(v * math.sin(o * q) for v, q in zip(sw, t))
            amp.append(2 * k * math.hypot(c, d))
        r["fundamental"] = amp[0]
        r["thd_%"] = 100 * math.hypot(*amp[1:]) / amp[0] if amp[0] else None
        r["armonicos_%"] = [round(100 * v / amp[0], 4) for v in amp[1:]] if amp[0] else None
    return json.dumps(r)
