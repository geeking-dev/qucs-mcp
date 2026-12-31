# SPDX-License-Identifier: GPL-2.0-or-later
"""Componentes admitidos y sus propiedades, tomados del codigo fuente de Qucs-S 26.2.0."""

# Propiedades (nombre, valor por defecto, visible) extraidas de Qucs-S 26.2.0
CATALOG = {
    "R": [
        ("R", "1 kOhm", 1), ("Temp", "26.85", 0), ("Tc1", "0.0", 0), ("Tc2", "0.0", 0), ("Tnom", "26.85", 0),
        ("Symbol", "european", 0),
    ],
    "C": [
        ("C", "1 nF", 1), ("V", "", 0), ("Symbol", "neutral", 0),
    ],
    "L": [
        ("L", "1 mH", 1), ("I", "", 0),
    ],
    "Diode": [
        ("Is", "1e-15 A", 1), ("N", "1", 1), ("Cj0", "10 fF", 1), ("M", "0.5", 0), ("Vj", "0.7 V", 0),
        ("Fc", "0.5", 0), ("Cp", "0.0 fF", 0), ("Isr", "0.0", 0), ("Nr", "2.0", 0), ("Rs", "0.0 Ohm", 0),
        ("Tt", "0.0 ps", 0), ("Ikf", "0", 0), ("Kf", "0.0", 0), ("Af", "1.0", 0), ("Ffe", "1.0", 0),
        ("Bv", "1000", 0), ("Ibv", "1 mA", 0), ("Temp", "26.85", 0), ("Xti", "3.0", 0), ("Eg", "1.11", 0),
        ("Tbv", "0.0", 0), ("Trs", "0.0", 0), ("Ttt1", "0.0", 0), ("Ttt2", "0.0", 0), ("Tm1", "0.0", 0),
        ("Tm2", "0.0", 0), ("Tnom", "26.85", 0), ("Area", "1.0", 0), ("Symbol", "normal", 0),
        ("UseGlobTemp", "yes", 0), ("LibName", "Generic", 0), ("CompName", "Generic", 0),
    ],
    "Vdc": [
        ("U", "1 V", 1),
    ],
    "Vac": [
        ("U", "1 V", 1), ("f", "1 kHz", 0), ("Phase", "0", 0), ("Theta", "0", 0), ("VO", "0", 0),
        ("TD", "0", 0),
    ],
    "Vrect": [
        ("U", "1 V", 1), ("TH", "1 ms", 1), ("TL", "1 ms", 1), ("Tr", "1 us", 0), ("Tf", "1 us", 0),
        ("Td", "0 ns", 0), ("U0", "0 V", 1),
    ],
    "Vpulse": [
        ("U1", "0 V", 1), ("U2", "1 V", 1), ("T1", "1 us", 1), ("T2", "1 ms", 1), ("Tr", "1 us", 0),
        ("Tf", "1 us", 0),
    ],
    "Idc": [
        ("I", "1 mA", 1),
    ],
    "OpAmp": [
        ("G", "1e6", 1), ("Umax", "15 V", 0),
    ],
    "VCVS": [
        ("G", "1", 1), ("T", "0", 1),
    ],
    "VCCS": [
        ("G", "1 S", 1), ("T", "0", 0),
    ],
    "Relais": [
        ("Vt", "0.5 V", 1), ("Vh", "0.1 V", 1), ("Ron", "0", 1), ("Roff", "1e12", 1), ("Temp", "26.85", 0),
        ("Type", "SPST", 1),
    ],
    "IProbe": [
    ],
    "_BJT": [
        ("Type", "npn", 1), ("Is", "1e-16", 1), ("Nf", "1", 1), ("Nr", "1", 0), ("Ikf", "0", 0),
        ("Ikr", "0", 0), ("Vaf", "0", 1), ("Var", "0", 0), ("Ise", "0", 0), ("Ne", "1.5", 0), ("Isc", "0", 0),
        ("Nc", "2", 0), ("Bf", "100", 1), ("Br", "1", 0), ("Rbm", "0", 0), ("Irb", "0", 0), ("Rc", "0", 0),
        ("Re", "0", 0), ("Rb", "0", 0), ("Cje", "0", 0), ("Vje", "0.75", 0), ("Mje", "0.33", 0),
        ("Cjc", "0", 0), ("Vjc", "0.75", 0), ("Mjc", "0.33", 0), ("Xcjc", "1.0", 0), ("Cjs", "0", 0),
        ("Vjs", "0.75", 0), ("Mjs", "0", 0), ("Fc", "0.5", 0), ("Tf", "0.0", 0), ("Xtf", "0.0", 0),
        ("Vtf", "0.0", 0), ("Itf", "0.0", 0), ("Tr", "0.0", 0), ("Temp", "26.85", 0), ("Kf", "0.0", 0),
        ("Af", "1.0", 0), ("Ffe", "1.0", 0), ("Kb", "0.0", 0), ("Ab", "1.0", 0), ("Fb", "1.0", 0),
        ("Ptf", "0.0", 0), ("Xtb", "0.0", 0), ("Xti", "3.0", 0), ("Eg", "1.11", 0), ("Tnom", "26.85", 0),
        ("Area", "1.0", 0), ("UseGlobTemp", "yes", 0), ("LibName", "Generic", 0), ("CompName", "Generic", 0),
    ],
    "_MOSFET": [
        ("Type", "nfet", 0), ("Vt0", "1.0 V", 1), ("Kp", "2e-5", 1), ("Gamma", "0.0", 0), ("Phi", "0.6 V", 0),
        ("Lambda", "0.0", 1), ("Rd", "0.0 Ohm", 0), ("Rs", "0.0 Ohm", 0), ("Rg", "0.0 Ohm", 0),
        ("Is", "1e-14 A", 0), ("N", "1.0", 0), ("W", "1 um", 0), ("L", "1 um", 0), ("Ld", "0.0", 0),
        ("Tox", "0.1 um", 0), ("Cgso", "0.0", 0), ("Cgdo", "0.0", 0), ("Cgbo", "0.0", 0), ("Cbd", "0.0 F", 0),
        ("Cbs", "0.0 F", 0), ("Pb", "0.8 V", 0), ("Mj", "0.5", 0), ("Fc", "0.5", 0), ("Cjsw", "0.0", 0),
        ("Mjsw", "0.33", 0), ("Tt", "0.0 ps", 0), ("Nsub", "0.0", 0), ("Nss", "0.0", 0), ("Tpg", "1", 0),
        ("Uo", "600.0", 0), ("Rsh", "0.0", 0), ("Nrd", "1", 0), ("Nrs", "1", 0), ("Cj", "0.0", 0),
        ("Js", "0.0", 0), ("Ad", "0.0", 0), ("As", "0.0", 0), ("Pd", "0.0 m", 0), ("Ps", "0.0 m", 0),
        ("Kf", "0.0", 0), ("Af", "1.0", 0), ("Ffe", "1.0", 0), ("Temp", "26.85", 0), ("Tnom", "26.85", 0),
        ("UseGlobTemp", "yes", 0), ("LibName", "Generic", 0), ("CompName", "Generic", 0),
    ],
    ".TR": [
        ("Type", "lin", 1), ("Start", "0", 1), ("Stop", "1 ms", 1), ("Points", "200", 0),
        ("IntegrationMethod", "Trapezoidal", 0), ("Order", "2", 0), ("InitialStep", "1 ns", 0),
        ("MinStep", "1e-16", 0), ("MaxIter", "150", 0), ("reltol", "0.001", 0), ("abstol", "1 pA", 0),
        ("vntol", "1 uV", 0), ("Temp", "26.85", 0), ("LTEreltol", "1e-3", 0), ("LTEabstol", "1e-6", 0),
        ("LTEfactor", "1", 0), ("Solver", "CroutLU", 0), ("relaxTSR", "no", 0), ("initialDC", "yes", 0),
        ("MaxStep", "0", 0),
    ],
    ".AC": [
        ("Type", "lin", 1), ("Start", "1 Hz", 1), ("Stop", "10 kHz", 1), ("Points", "200", 1),
        ("Noise", "no", 0),
    ],
    ".DC": [
        ("Temp", "26.85", 0), ("reltol", "0.001", 0), ("abstol", "1 pA", 0), ("vntol", "1 uV", 0),
        ("saveOPs", "no", 0), ("MaxIter", "150", 0), ("saveAll", "no", 0), ("convHelper", "none", 0),
        ("Solver", "CroutLU", 0),
    ],
}

# tipo -> modelo, pines (orden de Qucs-S), caja, orden SPICE, prefijo, propiedades fijas
# Los pines y las cajas estan copiados del codigo fuente de Qucs-S 26.2.0.
TWO = {"1": (-30, 0), "2": (30, 0)}
SRC = {"+": (30, 0), "-": (-30, 0)}
QUAD = {"c+": (-30, -30), "+": (30, -30), "-": (30, 30), "c-": (-30, 30)}
MOS = {"g": (-30, 0), "d": (0, -30), "s": (0, 30)}
BJT = {"b": (-30, 0), "c": (0, -30), "e": (0, 30)}
TYPES = {
    "R": ("R", TWO, (-30, -11, 30, 11), "12", {}),
    "C": ("C", TWO, (-30, -13, 30, 13), "12", {}),
    "L": ("L", TWO, (-30, -10, 30, 10), "12", {}),
    "D": ("Diode", {"k": (-30, 0), "a": (30, 0)}, (-30, -11, 30, 11), "ak", {}),
    "Vdc": ("Vdc", SRC, (-30, -14, 30, 14), "+-", {}),
    "Vac": ("Vac", SRC, (-30, -14, 30, 14), "+-", {}),
    "Vrect": ("Vrect", SRC, (-30, -14, 30, 14), "+-", {}),
    "Vpulse": ("Vpulse", SRC, (-30, -14, 30, 14), "+-", {}),
    "Idc": ("Idc", {"out": (30, 0), "in": (-30, 0)}, (-30, -14, 30, 14), ("in", "out"), {}),
    "OpAmp": ("OpAmp", {"in-": (-30, 20), "in+": (-30, -20), "out": (40, 0)}, (-30, -38, 30, 38), None, {}),
    "VCVS": ("VCVS", QUAD, (-30, -30, 30, 30), ("+", "-", "c+", "c-"), {}),
    "VCCS": ("VCCS", QUAD, (-30, -30, 30, 30), ("+", "-", "c+", "c-"), {}),
    "Switch": ("Relais", QUAD, (-48, -30, 45, 30), ("+", "-", "c+", "c-"), {"Type": "SPST"}),
    "IProbe": ("IProbe", {"+": (-30, 0), "-": (30, 0)}, (-30, -34, 30, 12), "+-", {}),
    "NPN": ("_BJT", BJT, (-30, -30, 10, 30), "cbe", {"Type": "npn"}),
    "PNP": ("_BJT", BJT, (-30, -30, 10, 30), "cbe", {"Type": "pnp"}),
    "NMOS": ("_MOSFET", MOS, (-30, -30, 10, 30), "dgss", {"Type": "nfet"}),
    "PMOS": ("_MOSFET", MOS, (-30, -30, 10, 30), "dgss", {"Type": "pfet", "Vt0": "-1.0 V"}),
}
