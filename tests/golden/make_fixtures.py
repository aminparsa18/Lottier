#!/usr/bin/env python3
"""Writes the static-shape fixtures of the golden images (planning.md M4 S6) into tests/fixtures/.

One feature per file, laid out to be looked at: a 100x100 composition, rendered at 200x200 by
`cargo xtask golden` (see tests/golden/manifest.toml). Our own files, so their licence is ours.

    python3 tests/golden/make_fixtures.py
"""

import json
import math
import os

OUT = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "fixtures")


def prop(v):
    return {"a": 0, "k": v}


def tr(p=(0, 0), a=(0, 0), s=(100, 100), r=0, o=100, sk=None, sa=None):
    t = {"ty": "tr", "p": prop(list(p)), "a": prop(list(a)), "s": prop(list(s)),
         "r": prop(r), "o": prop(o)}
    if sk is not None:
        t["sk"] = prop(sk)
        t["sa"] = prop(sa or 0)
    return t


def group(name, items, hidden=False, **t):
    g = {"ty": "gr", "nm": name, "it": items + [tr(**t)]}
    if hidden:
        g["hd"] = True
    return g


def rect(p, s, r=0, d=1):
    return {"ty": "rc", "d": d, "p": prop(list(p)), "s": prop(list(s)), "r": prop(r)}


def rect_nod(p, s, r=0):
    return {"ty": "rc", "p": prop(list(p)), "s": prop(list(s)), "r": prop(r)}


def ellipse(p, s, d=1):
    return {"ty": "el", "d": d, "p": prop(list(p)), "s": prop(list(s))}


def star(p, outer, inner, points, r=0, os_=0, is_=0, sy=1, d=1):
    s = {"ty": "sr", "sy": sy, "d": d, "p": prop(list(p)), "or": prop(outer), "os": prop(os_),
         "r": prop(r), "pt": prop(points)}
    if sy == 1:
        s["ir"] = prop(inner)
        s["is"] = prop(is_)
    return s


def path(vertices, closed=True, ins=None, outs=None):
    n = len(vertices)
    zero = [[0, 0]] * n
    return {"ty": "sh", "ks": prop({"c": closed, "v": [list(v) for v in vertices],
                                    "i": ins or zero, "o": outs or zero})}


def fill(c, o=100, r=1, hidden=False):
    f = {"ty": "fl", "c": prop(list(c) + [1]), "o": prop(o), "r": r}
    if hidden:
        f["hd"] = True
    return f


def stroke(c, w, o=100, lc=2, lj=2, ml=4, dashes=None):
    s = {"ty": "st", "c": prop(list(c) + [1]), "o": prop(o), "w": prop(w), "lc": lc, "lj": lj,
         "ml": ml}
    if dashes:
        # Names as After Effects writes them ("Dash", "Gap", "Dash 2", "Offset"). They must be
        # unique: lottie-web's expression interface defines one property per name and throws
        # on a repeated one ("Cannot redefine property"), which silently leaves the whole layer
        # out of its SVG.
        names = {"d": "Dash", "g": "Gap", "o": "Offset"}
        seen = {}
        entries = []
        for n, v in dashes:
            seen[n] = seen.get(n, 0) + 1
            nm = names[n] + ("" if seen[n] == 1 else f" {seen[n]}")
            entries.append({"n": n, "nm": nm, "v": prop(v)})
        s["d"] = entries
    return s


def stops(colors, opacities=()):
    """colors: [(offset, (r, g, b))], opacities: [(offset, a)]."""
    k = [x for off, c in colors for x in (off, *c)] + [x for off, a in opacities for x in (off, a)]
    return {"p": len(colors), "k": prop(k)}


def gradient(ty, t, s, e, colors, opacities=(), o=100, h=0, a=0, **extra):
    g = {"ty": ty, "t": t, "s": prop(list(s)), "e": prop(list(e)), "o": prop(o),
         "g": stops(colors, opacities)}
    if t == 2:
        g["h"] = prop(h)
        g["a"] = prop(a)
    if ty == "gf":
        g["r"] = 1
    g.update(extra)
    return g


def ks(p=(0, 0), a=(0, 0), s=(100, 100), r=0, o=100):
    return {"a": prop(list(a)), "p": prop(list(p)), "s": prop(list(s)), "r": prop(r), "o": prop(o)}


def shape_layer(ind, name, shapes, k=None, ip=0, op=30, parent=None, **extra):
    layer = {"ddd": 0, "ind": ind, "ty": 4, "nm": name, "ip": ip, "op": op, "st": 0, "sr": 1,
             "bm": 0, "ks": k or ks(), "shapes": shapes}
    if parent is not None:
        layer["parent"] = parent
    layer.update(extra)
    return layer


def solid_layer(ind, name, color, w, h, k=None, **extra):
    layer = {"ddd": 0, "ind": ind, "ty": 1, "nm": name, "ip": 0, "op": 30, "st": 0, "sr": 1,
             "bm": 0, "ks": k or ks(), "sc": color, "sw": w, "sh": h}
    layer.update(extra)
    return layer


def null_layer(ind, name, k, **extra):
    layer = {"ddd": 0, "ind": ind, "ty": 3, "nm": name, "ip": 0, "op": 30, "st": 0, "sr": 1,
             "ks": k}
    layer.update(extra)
    return layer


def write(name, layers, w=100, h=100):
    doc = {"v": "5.7.4", "fr": 30, "ip": 0, "op": 30, "w": w, "h": h, "nm": name, "ddd": 0,
           "assets": [], "layers": layers}
    with open(os.path.join(OUT, f"{name}.json"), "w") as f:
        json.dump(doc, f, indent=1)
        f.write("\n")


RED = (0.9, 0.2, 0.15)
BLUE = (0.15, 0.3, 0.9)
GREEN = (0.2, 0.7, 0.3)
YELLOW = (0.95, 0.8, 0.1)
DARK = (0.15, 0.15, 0.2)


def pentagram(cx, cy, r):
    pts = [(cx + r * math.sin(i * 4 * math.pi / 5), cy - r * math.cos(i * 4 * math.pi / 5))
           for i in range(5)]
    return [(round(x, 3), round(y, 3)) for x, y in pts]


# Fill rules: a self-intersecting pentagram and two overlapping squares under one fill.
write("scene-fill-rules", [shape_layer(1, "shapes", [
    group("nonzero", [path(pentagram(27, 30, 22)), fill(RED, r=1)]),
    group("evenodd", [path(pentagram(73, 30, 22)), fill(BLUE, r=2)]),
    group("overlap-nonzero", [rect((20, 72), (26, 26)), rect((34, 80), (26, 26)), fill(GREEN, r=1)]),
    group("overlap-evenodd", [rect((66, 72), (26, 26)), rect((80, 80), (26, 26)), fill(GREEN, r=2)]),
])])

# Caps on open lines.
write("scene-stroke-caps", [shape_layer(1, "shapes", [
    group(f"cap{lc}", [path([(25, y), (75, y)], closed=False), stroke(BLUE, 10, lc=lc)])
    for lc, y in [(1, 25), (2, 50), (3, 75)]
])])

# Joins on zigzags, and a sharp turn over the miter limit (drawn as a bevel).
zig = lambda y: [(15, y + 8), (32, y - 8), (49, y + 8), (66, y - 8), (83, y + 8)]
write("scene-stroke-joins", [shape_layer(1, "shapes", [
    group("miter", [path(zig(18), closed=False), stroke(RED, 6, lc=1, lj=1, ml=10)]),
    group("round", [path(zig(42), closed=False), stroke(GREEN, 6, lc=1, lj=2)]),
    group("bevel", [path(zig(66), closed=False), stroke(BLUE, 6, lc=1, lj=3)]),
    group("miter-limit", [path([(20, 96), (50, 82), (80, 96)], closed=False),
                          stroke(DARK, 5, lc=1, lj=1, ml=1.5)]),
])])

# Dashes: offsets, an odd pattern, and where dashes start on shapes of each direction (D15).
write("scene-stroke-dashes", [shape_layer(1, "shapes", [
    group("line", [path([(10, 12), (90, 12)], closed=False),
                   stroke(DARK, 4, lc=1, dashes=[("d", 8), ("g", 4), ("o", 3)])]),
    group("odd", [path([(10, 24), (90, 24)], closed=False),
                  stroke(RED, 4, lc=2, dashes=[("d", 6), ("g", 3), ("d", 1)])]),
    group("circle-cw", [ellipse((28, 56), (36, 36), d=1),
                        stroke(BLUE, 4, lc=1, dashes=[("d", 20), ("g", 8)])]),
    group("circle-ccw", [ellipse((72, 56), (36, 36), d=3),
                         stroke(BLUE, 4, lc=1, dashes=[("d", 20), ("g", 8)])]),
    group("rect-no-d", [rect_nod((28, 88), (36, 14)),
                        stroke(GREEN, 3, lc=1, lj=1, dashes=[("d", 18), ("g", 6)])]),
    group("rect-cw", [rect((72, 88), (36, 14), d=1),
                      stroke(GREEN, 3, lc=1, lj=1, dashes=[("d", 18), ("g", 6)])]),
])])

# Linear gradients: three colour stops with opacity stops at other positions, and a diagonal.
write("scene-gradient-linear", [shape_layer(1, "shapes", [
    group("opacity-stops", [rect((50, 28), (84, 36)),
                            gradient("gf", 1, (8, 0), (92, 0),
                                     [(0, RED), (0.5, YELLOW), (1, BLUE)],
                                     [(0, 1), (0.3, 0.2), (1, 1)])]),
    group("diagonal", [rect((50, 72), (84, 36), r=8),
                       gradient("gf", 1, (8, 54), (92, 90), [(0, GREEN), (0.6, BLUE), (1, DARK)])]),
])])

# Radial gradients: plain, with a highlight (D18), and with opacity stops.
write("scene-gradient-radial", [shape_layer(1, "shapes", [
    group("plain", [ellipse((27, 30), (40, 40)),
                    gradient("gf", 2, (27, 30), (47, 30), [(0, YELLOW), (1, RED)])]),
    group("highlight", [ellipse((73, 30), (40, 40)),
                        gradient("gf", 2, (73, 30), (93, 30), [(0, (1, 1, 1)), (1, BLUE)],
                                 h=60, a=45)]),
    group("opacity", [rect((50, 75), (80, 36)),
                      gradient("gf", 2, (50, 75), (90, 75), [(0, GREEN), (1, DARK)],
                               [(0, 1), (1, 0)])]),
])])

# Gradient strokes, linear and radial.
write("scene-gradient-stroke", [shape_layer(1, "shapes", [
    group("linear", [rect((50, 28), (76, 32), r=10),
                     gradient("gs", 1, (12, 0), (88, 0), [(0, RED), (1, BLUE)], w=prop(8),
                              lc=2, lj=2, ml=4)]),
    group("radial", [ellipse((50, 74), (60, 30)),
                     gradient("gs", 2, (50, 74), (80, 74), [(0, YELLOW), (1, GREEN)], w=prop(7),
                              lc=1, lj=1, ml=4, h=30, a=0)]),
])])

# Group transforms: rotation, non-uniform scale, skew along two axes, anchor.
square = lambda: [rect((0, 0), (24, 24)), fill(BLUE)]
write("scene-transforms", [shape_layer(1, "shapes", [
    group("rotate", square(), p=(27, 27), r=30),
    group("scale", square(), p=(73, 27), s=(150, 60)),
    group("skew", square(), p=(27, 73), sk=25, sa=0),
    group("skew-axis", square(), p=(73, 73), sk=20, sa=45, a=(6, 6)),
])])

# Parenting: a rotated, scaled null with a child and a grandchild; the null's opacity is not
# inherited.
write("scene-parenting", [
    shape_layer(3, "grandchild", [group("g", [ellipse((0, 0), (14, 14)), fill(YELLOW)])],
                k=ks(p=(20, 0), r=45), parent=2),
    shape_layer(2, "child", [group("g", [rect((0, 0), (28, 16)), fill(RED)])],
                k=ks(p=(18, 0)), parent=1),
    null_layer(1, "null", ks(p=(40, 50), s=(130, 130), r=-20, o=30)),
])

# Opacity: a group over two overlapping fills, a fill and a stroke under one group opacity, and
# a layer opacity over overlapping groups.
write("scene-opacity", [
    shape_layer(2, "layer-opacity", [
        group("a", [rect((40, 78), (36, 24)), fill(RED)]),
        group("b", [rect((60, 82), (36, 24)), fill(BLUE)]),
    ], k=ks(o=50)),
    shape_layer(1, "groups", [
        group("overlap", [rect((22, 30), (26, 26)), fill(RED), rect((36, 38), (26, 26)), fill(BLUE)],
              o=50),
        group("fill-stroke", [ellipse((74, 34), (30, 30)), stroke(DARK, 8), fill(YELLOW)], o=60),
    ]),
])

# Solid layers: transformed and translucent, over a shape.
write("scene-solid", [
    solid_layer(2, "solid", "#3366e6", 40, 30, k=ks(p=(50, 50), a=(20, 15), r=25, s=(120, 100), o=70)),
    shape_layer(1, "under", [group("g", [ellipse((50, 50), (70, 70)), fill(YELLOW)])]),
])

# Layer blend modes over a striped background.
write("scene-blend-modes", [
    shape_layer(3, "multiply", [group("g", [ellipse((34, 50), (44, 44)), fill((0.9, 0.5, 0.2))])],
                bm=1),
    shape_layer(2, "screen", [group("g", [ellipse((66, 50), (44, 44)), fill((0.2, 0.5, 0.9))])],
                bm=2),
    shape_layer(1, "stripes", [
        group("dark", [rect((50, 25), (100, 50)), fill(DARK)]),
        group("light", [rect((50, 75), (100, 50)), fill((0.85, 0.85, 0.8))]),
    ]),
])

# Hidden items: a hidden shape, a hidden fill above a visible one, a hidden layer.
write("scene-hidden", [
    shape_layer(2, "hidden-layer", [group("g", [rect((50, 50), (90, 90)), fill(DARK)])], hd=True),
    shape_layer(1, "shapes", [group("g", [
        dict(ellipse((70, 30), (30, 30)), hd=True),
        rect((35, 50), (40, 40)),
        fill(GREEN, hidden=True),
        fill(RED),
    ])]),
])

# A hidden group: Lottier skips it (the spec); lottie-web draws it (D24).
write("scene-hidden-group", [shape_layer(1, "shapes", [
    group("visible", [rect((30, 50), (36, 36)), fill(BLUE)]),
    group("hidden", [ellipse((70, 50), (36, 36)), fill(RED)], hidden=True),
])])

# In and out points: one layer for frames 0-9, another for 10-19 (checked at 0 and 15).
write("scene-in-out", [
    shape_layer(2, "early", [group("g", [rect((35, 50), (40, 40)), fill(RED)])], ip=0, op=10),
    shape_layer(1, "late", [group("g", [ellipse((65, 50), (40, 40)), fill(BLUE)])], ip=10, op=20),
])

# Stars and polygons: roundness, rotation, a fractional point count (rounded down).
write("scene-polystar", [shape_layer(1, "shapes", [
    group("round-star", [star((27, 30), 22, 10, 5, os_=40, is_=60), fill(RED)]),
    group("polygon", [star((73, 30), 22, 0, 6, r=15, sy=2), fill(BLUE)]),
    group("fraction", [star((27, 74), 22, 9, 3.7, r=10), fill(GREEN)]),
    group("stroked", [star((73, 74), 20, 9, 7), stroke(DARK, 3, lj=1, ml=4)]),
])])

# Rounded rectangles: small, large, and a radius above half the shorter side.
write("scene-rounded-rect", [shape_layer(1, "shapes", [
    group("small", [rect((28, 28), (40, 30), r=4), fill(RED)]),
    group("large", [rect((72, 28), (40, 30), r=12), fill(BLUE)]),
    group("over", [rect((50, 72), (80, 30), r=40), fill(GREEN), stroke(DARK, 3)]),
])])

# Letterboxed (rendered 200x100): content past the composition's edges is clipped (D23).
write("scene-letterbox", [shape_layer(1, "shapes", [
    group("big", [ellipse((50, 50), (130, 70)), fill(BLUE)]),
    group("corner", [rect((95, 5), (30, 30)), fill(RED)]),
])])

# Paint scope (D24): a fill outside a group covers a shape inside it; a sibling group after the
# fill is not covered; a stroke after a fill draws under it.
write("scene-paint-scope", [shape_layer(1, "shapes", [
    group("outer", [
        group("inner", [ellipse((0, 0), (30, 30))], p=(30, 35)),
        fill(RED),
        group("sibling", [rect((0, 0), (26, 26)), fill(BLUE)], p=(72, 35)),
    ]),
    group("order", [rect((50, 75), (60, 26)), fill(YELLOW), stroke(DARK, 10)]),
])])

# Strokes and non-uniform scale: a stroke inside a scaled group is stretched; a stroke outside
# it is not (D24).
write("scene-stroke-scale", [shape_layer(1, "shapes", [
    group("inside", [ellipse((0, 0), (20, 20)), stroke(RED, 4)], p=(50, 28), s=(300, 100)),
    group("outside", [group("scaled", [ellipse((0, 0), (20, 20))], s=(300, 100)), stroke(BLUE, 4)],
          p=(50, 72)),
])])

# Not compared yet (mattes are M5): a luma matte of grey and primary bands over opaque white,
# whose lottie-web render settles D20's colour space (planning.md M4 S6). The output alpha in
# each band is the matte's luminance.
BANDS = [(0.2, 0.2, 0.2), (0.4, 0.4, 0.4), (0.5, 0.5, 0.5), (0.6, 0.6, 0.6), (0.8, 0.8, 0.8),
         (1, 0, 0), (0, 1, 0), (0, 0, 1), (1, 1, 1), (0, 0, 0)]
write("scene-luma-matte", [
    shape_layer(1, "matte", [group(f"band{i}", [rect((5 + 10 * i, 50), (10, 100)), fill(c)])
                             for i, c in enumerate(BANDS)], td=1),
    solid_layer(2, "white", "#ffffff", 100, 100, tt=3),
])

print("wrote fixtures to", os.path.normpath(OUT))
