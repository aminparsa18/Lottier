#!/usr/bin/env python3
"""Writes the golden-image fixtures (planning.md M4 S6, M5) into tests/fixtures/.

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


def write(name, layers, w=100, h=100, assets=(), op=30):
    doc = {"v": "5.7.4", "fr": 30, "ip": 0, "op": op, "w": w, "h": h, "nm": name, "ddd": 0,
           "assets": list(assets), "layers": layers}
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

# A luma matte of grey and primary bands over opaque white, whose lottie-web render settled
# D20's colour space (planning.md M4 S6; compared since M5.5). The output alpha in
# each band is the matte's luminance.
BANDS = [(0.2, 0.2, 0.2), (0.4, 0.4, 0.4), (0.5, 0.5, 0.5), (0.6, 0.6, 0.6), (0.8, 0.8, 0.8),
         (1, 0, 0), (0, 1, 0), (0, 0, 1), (1, 1, 1), (0, 0, 0)]
write("scene-luma-matte", [
    shape_layer(1, "matte", [group(f"band{i}", [rect((5 + 10 * i, 50), (10, 100)), fill(c)])
                             for i, c in enumerate(BANDS)], td=1),
    solid_layer(2, "white", "#ffffff", 100, 100, tt=3),
])


# --- Animation (planning.md M5.1) ----------------------------------------------------------------
#
# Keyframes as After Effects writes them: values always arrays, every eased keyframe with both
# handles (lottie-web reads `o.x` on any keyframe that is not a hold), the last one without.

LINEAR = ((0, 0), (1, 1))
EASE = ((0.333, 0), (0.667, 1))
OVERSHOOT = ((0.5, -0.5), (0.5, 1.5))


def kf(t, v, ease=LINEAR, hold=False, to=None, ti=None, last=False, axes=1):
    k = {"t": t, "s": v if isinstance(v, list) else [v]}
    if hold:
        k["h"] = 1
    elif not last:
        (ox, oy), (ix, iy) = ease
        if axes == 0:
            # Scalar handles, as After Effects writes them on spatial properties.
            k["o"], k["i"] = {"x": ox, "y": oy}, {"x": ix, "y": iy}
        else:
            k["o"], k["i"] = {"x": [ox] * axes, "y": [oy] * axes}, {"x": [ix] * axes, "y": [iy] * axes}
    if to is not None:
        k["to"], k["ti"] = list(to), list(ti)
    return k


def anim(*keys):
    return {"a": 1, "k": list(keys)}


def frames3(v0, v1, v2, ease=LINEAR, axes=1):
    """Keyframes at 0, 10 and 20."""
    return anim(kf(0, v0, ease, axes=axes), kf(10, v1, ease, axes=axes), kf(20, v2, last=True))


# Layer transform: position (linear), rotation (eased), scale (hold then linear), opacity and
# anchor, on a square layer; a static layer as a reference point.
write("scene-anim-transform", [
    shape_layer(1, "moving", [rect((0, 0), (24, 24)), fill(BLUE)], k={
        "a": frames3([0, 0], [6, 6], [0, 0]),
        "p": frames3([20, 25], [80, 25], [50, 75]),
        "s": anim(kf(0, [100, 100], hold=True), kf(10, [150, 60]), kf(20, [80, 120], last=True)),
        "r": frames3(0, 90, 45, EASE),
        "o": frames3(100, 40, 100),
    }),
    shape_layer(2, "still", [rect((50, 50), (6, 6)), fill(DARK)]),
])

# Easing: four bars growing to the right over 0-20 with linear, ease, overshoot and hold, and a
# fifth eased per axis (x eased, y linear), so every frame shows the curves side by side.
def bar(y, ease, hold=False, per_axis=False):
    if per_axis:
        k0 = {"t": 0, "s": [5, y - 4], "o": {"x": [0.333, 0], "y": [0, 0]},
              "i": {"x": [0.667, 1], "y": [1, 1]}}
        p = anim(k0, kf(20, [75, y + 4], last=True))
    else:
        p = anim(kf(0, [5, y], ease, hold=hold, axes=2), kf(20, [75, y], last=True))
    t = {"ty": "tr", "p": p, "a": prop([0, 0]), "s": prop([100, 100]), "r": prop(0), "o": prop(100)}
    return {"ty": "gr", "nm": f"bar{y}", "it": [rect((10, 0), (20, 10)), fill(BLUE), t]}


write("scene-anim-easing", [shape_layer(1, "bars", [
    bar(15, LINEAR), bar(32, EASE), bar(49, OVERSHOOT), bar(66, LINEAR, hold=True),
    bar(83, None, per_axis=True),
])])

# Spatial bezier: an arrow moving along an S curve with auto-orient, and a dot following the
# same curve without it, 14 units above (its anchor); then a straight segment whose
# tangents are zero.
ARROW = path([(-10, -6), (10, 0), (-10, 6), (-5, 0)])
spatial = anim(
    kf(0, [15, 80], EASE, to=(0, -60), ti=(-40, 0), axes=0),
    kf(15, [55, 25], EASE, to=(40, 0), ti=(0, -30), axes=0),
    kf(25, [85, 75], LINEAR, to=(0, 0), ti=(0, 0), axes=0),
    kf(29, [85, 95], last=True),
)
write("scene-anim-spatial", [
    shape_layer(1, "arrow", [ARROW, fill(RED)], k={"p": spatial, "a": prop([0, 0]),
                "s": prop([100, 100]), "r": prop(0), "o": prop(100)}, ao=1),
    shape_layer(2, "dot", [ellipse((0, 0), (6, 6)), fill(DARK)], k={"p": spatial,
                "a": prop([0, 14]), "s": prop([100, 100]), "r": prop(0), "o": prop(100)}),
])

# Path morph: a square into a rounded diamond and back to a wider shape, vertex by vertex with
# tangents animating too.
def shape_kf(t, verts, ins, outs, ease=EASE, last=False):
    return kf(t, [{"c": True, "v": verts, "i": ins, "o": outs}], ease, last=last)


Z4 = [[0, 0]] * 4
write("scene-anim-path", [shape_layer(1, "morph", [
    {"ty": "sh", "ks": anim(
        shape_kf(0, [[25, 25], [75, 25], [75, 75], [25, 75]], Z4, Z4),
        shape_kf(10, [[50, 10], [90, 50], [50, 90], [10, 50]],
                 [[-15, 0], [0, -15], [15, 0], [0, 15]], [[15, 0], [0, 15], [-15, 0], [0, -15]]),
        shape_kf(20, [[10, 35], [90, 35], [80, 70], [20, 70]], Z4, Z4, last=True),
    )},
    fill(GREEN), stroke(DARK, 3),
])])

# Paints: fill colour and opacity, stroke width and colour, a dash offset, gradient stops and
# end point.
dash_stroke = stroke(DARK, 4, lc=1)
dash_stroke["d"] = [{"n": "d", "nm": "Dash", "v": prop(8)}, {"n": "g", "nm": "Gap", "v": prop(6)},
                    {"n": "o", "nm": "Offset", "v": frames3(0, 14, 40)}]
grad = gradient("gf", 1, (-20, 0), (20, 0), [(0, RED), (1, BLUE)])
grad["g"] = {"p": 2, "k": frames3([0, *RED, 1, *BLUE], [0.3, *YELLOW, 0.7, *GREEN],
                                  [0, *BLUE, 1, *RED])}
grad["e"] = frames3([20, 0], [0, 20], [20, 0])
write("scene-anim-paint", [shape_layer(1, "paints", [
    group("fill", [rect((25, 25), (36, 36)),
                   {"ty": "fl", "c": frames3([*RED, 1], [*BLUE, 1], [*YELLOW, 1], axes=4),
                    "o": frames3(100, 30, 100), "r": 1}]),
    group("stroke", [ellipse((75, 25), (30, 30)),
                     {"ty": "st", "c": frames3([*GREEN, 1], [*DARK, 1], [*RED, 1], axes=4),
                      "o": prop(100), "w": frames3(2, 9, 4), "lc": 2, "lj": 2, "ml": 4}]),
    group("dash", [path([(10, 75), (45, 75)], closed=False), dash_stroke]),
    group("gradient", [rect((0, 0), (36, 36)), grad], p=(75, 75)),
])])

# Shape parameters: rectangle size and roundness, ellipse size and position, star radii,
# rotation and point count (rounded down by lottie-web).
st = star((75, 72), 22, 10, 5)
st["or"], st["ir"] = frames3(22, 14, 24), frames3(10, 4, 12)
st["r"], st["pt"] = frames3(0, 72, 20), frames3(5, 8.5, 3)
write("scene-anim-shapes", [shape_layer(1, "shapes", [
    group("rect", [{"ty": "rc", "d": 1, "p": prop([28, 28]), "s": frames3([40, 20], [20, 40], [44, 44], axes=2),
                    "r": frames3(0, 10, 4)}, fill(RED)]),
    group("ellipse", [{"ty": "el", "d": 1, "p": frames3([72, 28], [78, 22], [72, 30], axes=2),
                       "s": frames3([20, 20], [36, 14], [10, 30], axes=2)}, fill(BLUE)]),
    group("star", [st, fill(YELLOW), stroke(DARK, 2)]),
    group("poly", [star((28, 72), 18, 0, 3, sy=2) | {"pt": frames3(3, 6, 4), "r": frames3(0, 60, 0)},
                   fill(GREEN)]),
])])


# --- Precompositions and time (planning.md M5.3) --------------------------------------------------


def precomp_layer(ind, name, ref, w, h, k=None, ip=0, op=30, st=0, sr=1, **extra):
    layer = {"ddd": 0, "ind": ind, "ty": 0, "nm": name, "refId": ref, "w": w, "h": h, "ip": ip,
             "op": op, "st": st, "sr": sr, "bm": 0, "ks": k or ks()}
    layer.update(extra)
    return layer


def asset(id_, layers):
    return {"id": id_, "nm": id_, "layers": layers}


# One asset drawn twice: scaled to half at the top left, and turned with 60% opacity at the
# bottom right with a 60 x 60 clip that cuts its content. Inside, a ring parented to a null
# and a square larger than the clip on two sides.
card = asset("card", [
    shape_layer(1, "ring", [ellipse((0, 0), (40, 40)), stroke(RED, 8)], parent=3),
    shape_layer(2, "block", [rect((60, 40), (90, 50)), fill(BLUE)]),
    null_layer(3, "centre", ks(p=(40, 45))),
])
write("scene-precomp", [
    precomp_layer(1, "small", "card", 100, 100, k=ks(p=(2, 2), s=(50, 50))),
    precomp_layer(2, "turned", "card", 60, 60, k=ks(p=(62, 40), a=(30, 30), r=20, o=60)),
], assets=[card])

# Time: five rows drawing one asset, a bar crossing its 100 x 20 frame over inner frames 0-20
# with a dot shown from inner frame 5 to 15. Rows: as is; started 10 frames late (st); at half
# speed (sr 2); time-remapped from 0.6 s back to 0 over outer frames 0-20 (reversed); played
# backwards from outer frame 20 (st 20, sr -1, as Skia's time-reverse test).
bar = asset("bar", [
    shape_layer(1, "bar", [rect((5, 10), (10, 16)), fill(BLUE)], op=100, k={
        "a": prop([0, 0]), "s": prop([100, 100]), "r": prop(0), "o": prop(100),
        "p": anim(kf(0, [0, 0]), kf(20, [90, 0], last=True)),
    }),
    shape_layer(2, "dot", [ellipse((96, 10), (6, 6)), fill(RED)], ip=5, op=15),
    solid_layer(3, "track", "#e6e6e6", 100, 20, op=100),
])
remap = anim(kf(0, 0.6), kf(20, 0.0, last=True))
write("scene-precomp-time", [
    precomp_layer(1, "plain", "bar", 100, 20, k=ks(p=(0, 0))),
    precomp_layer(2, "offset", "bar", 100, 20, k=ks(p=(0, 20)), st=10),
    precomp_layer(3, "stretched", "bar", 100, 20, k=ks(p=(0, 40)), sr=2),
    precomp_layer(4, "remapped", "bar", 100, 20, k=ks(p=(0, 60)), tm=remap),
    precomp_layer(5, "reversed", "bar", 100, 20, k=ks(p=(0, 80)), st=20, sr=-1),
], assets=[bar])

# Nesting: the root draws "outer" (offset by 4 frames, turned 10°, at 80% opacity over its two
# overlapping layers), which draws "inner" twice (one stretched 2x in time) clipped to 50 x 40,
# whose square moves and spins with the innermost time.
inner = asset("inner", [
    shape_layer(1, "spin", [rect((0, 0), (24, 24)), fill(GREEN), stroke(DARK, 3)], op=100, k={
        "a": prop([0, 0]), "s": prop([100, 100]), "o": prop(100),
        "p": anim(kf(0, [10, 20]), kf(20, [45, 20], last=True)),
        "r": anim(kf(0, 0), kf(20, 180, last=True)),
    }),
])
outer = asset("outer", [
    precomp_layer(1, "fast", "inner", 50, 40, k=ks(p=(0, 0)), op=100),
    precomp_layer(2, "slow", "inner", 50, 40, k=ks(p=(20, 30)), op=100, sr=2),
    solid_layer(3, "back", "#f0c020", 70, 70, op=100),
])
write("scene-precomp-nested", [
    precomp_layer(1, "outer", "outer", 70, 70, k=ks(p=(50, 50), a=(35, 35), r=10, o=80), st=-4),
], assets=[outer, inner])


# --- Masks (planning.md M5.4, D31) ----------------------------------------------------------------

K = 0.5523  # a circle's tangent length per unit radius, as After Effects writes it


def circle(cx, cy, r, ccw=False):
    """A closed bezier circle: top, right, bottom, left (clockwise on screen), or the reverse."""
    k = K * r
    v = [(cx, cy - r), (cx + r, cy), (cx, cy + r), (cx - r, cy)]
    i = [(-k, 0), (0, -k), (k, 0), (0, k)]
    o = [(k, 0), (0, k), (-k, 0), (0, -k)]
    if ccw:
        v, i, o = v[::-1], o[::-1], i[::-1]
    return {"c": True, "v": [list(p) for p in v], "i": [list(p) for p in i],
            "o": [list(p) for p in o]}


def poly(points, closed=True):
    zero = [[0, 0]] * len(points)
    return {"c": closed, "v": [list(p) for p in points], "i": zero, "o": zero}


def mask(mode, shape, o=100, inv=False, x=0, name="Mask"):
    """`shape` is a bezier value, or keyframes from `anim`; `o` and `x` numbers or keyframes."""
    pt = shape if "a" in shape else prop(shape)
    m = {"mode": mode, "inv": inv, "pt": pt, "nm": name}
    m["o"] = o if isinstance(o, dict) else prop(o)
    m["x"] = x if isinstance(x, dict) else prop(x)
    return m


def masks(*ms):
    """Unique names, as After Effects writes them (lottie-web's expression interface keys masks
    by name)."""
    return [m | {"nm": f"Mask {n}"} for n, m in enumerate(ms, 1)]


def panel(ind, col, row, color, ms, size=28, step=33, **extra):
    """A `size` square solid at grid cell (`col`, `row`) with masks in its own space."""
    return solid_layer(ind, f"panel {ind}", color, size, size,
                       k=ks(p=(3 + step * col, 3 + step * row)), hasMask=True,
                       masksProperties=ms, **extra)


def backdrop(ind, cells, size=28, step=33):
    """Light squares under the panels, so a panel a mask empties still shows its place."""
    return shape_layer(ind, "backdrop", [
        group(f"cell {c},{r}", [rect((3 + step * c + size / 2, 3 + step * r + size / 2),
                                     (size, size)), fill((0.9, 0.9, 0.92))])
        for c, r in cells])


GRID = [(c, r) for r in range(3) for c in range(3)]
SQ = poly([(4, 4), (24, 4), (24, 24), (4, 24)])

# Modes, one panel each: add; subtract first (the coverage starts full); add then intersect;
# add then subtract (a ring); lighten, darken and difference over an add (all drawn as add:
# two discs); a none mask before an add (ignored); an open add path (no area: the panel is
# empty).
write("scene-mask-modes", [
    panel(1, 0, 0, "#2648e6", masks(mask("a", circle(14, 14, 11)))),
    panel(2, 1, 0, "#2648e6", masks(mask("s", circle(14, 14, 9)))),
    panel(3, 2, 0, "#2648e6", masks(mask("a", SQ), mask("i", circle(20, 20, 12)))),
    panel(4, 0, 1, "#e6331f", masks(mask("a", circle(14, 14, 12)), mask("s", circle(14, 14, 6)))),
    panel(5, 1, 1, "#e6331f", masks(mask("a", circle(10, 10, 8)), mask("l", circle(18, 18, 8)))),
    panel(6, 2, 1, "#e6331f", masks(mask("a", circle(10, 10, 8)), mask("d", circle(18, 18, 8)))),
    panel(7, 0, 2, "#33b24d", masks(mask("a", circle(10, 10, 8)), mask("f", circle(18, 18, 8)))),
    panel(8, 1, 2, "#33b24d", masks(mask("n", circle(14, 14, 12)), mask("a", poly([(14, 2), (26, 26), (2, 26)])))),
    panel(9, 2, 2, "#33b24d", masks(mask("a", poly([(4, 4), (24, 4), (24, 24), (4, 24)], closed=False)))),
    backdrop(10, GRID),
])

# Opacity and inversion: add at 50%; two adds at 50% (75% where they overlap); an inverted
# add (the outside; the path winds counter-clockwise, the only way lottie-web's geometric
# inversion agrees with the spec's, D31); an inverted subtract at 60% as the first mask (40%
# outside, full inside); add then intersect at 50%; a masked shape layer at 70% whose two
# overlapping fills are masked as one group.
write("scene-mask-opacity", [
    panel(1, 0, 0, "#2648e6", masks(mask("a", circle(14, 14, 11), o=50))),
    panel(2, 1, 0, "#2648e6", masks(mask("a", circle(10, 14, 9), o=50), mask("a", circle(18, 14, 9), o=50))),
    panel(3, 2, 0, "#2648e6", masks(mask("a", circle(14, 14, 9, ccw=True), inv=True))),
    panel(4, 0, 1, "#e6331f", masks(mask("s", circle(14, 14, 9, ccw=True), o=60, inv=True))),
    panel(5, 1, 1, "#e6331f", masks(mask("a", SQ), mask("i", circle(20, 20, 12), o=50))),
    shape_layer(6, "group", [
        group("top", [rect((12, 14), (16, 16)), fill(BLUE)]),
        group("under", [rect((18, 16), (16, 16)), fill(YELLOW)]),
    ], k=ks(p=(69, 36), o=70), hasMask=True,
        masksProperties=masks(mask("a", circle(15, 15, 13), o=60))),
    backdrop(7, [(c, r) for r in range(2) for c in range(3)]),
], op=30)

# Expansion (lottie-web's, D31): a square grown by 3; a triangle grown by 3 at 50% opacity
# (the stroke stays opaque); a square shrunk by 3.5 (its edge moves in 3); an inverted circle
# grown by 3 (the hole shrinks) and an inverted square shrunk by 3.5 (the hole widens by 3).
# The stroke is open at the first vertex (notched corners). lottie-web erodes with a square, as
# Lottier's inset does only along straight edges, so the shrunk shapes are squares.
write("scene-mask-expansion", [
    panel(1, 0, 0, "#2648e6", masks(mask("a", poly([(8, 8), (20, 8), (20, 20), (8, 20)]), x=3))),
    panel(2, 1, 0, "#2648e6", masks(mask("a", poly([(14, 6), (22, 22), (6, 22)]), o=50, x=3))),
    panel(3, 2, 0, "#2648e6", masks(mask("a", poly([(4, 4), (24, 4), (24, 24), (4, 24)]), x=-3.5))),
    panel(4, 0, 1, "#e6331f", masks(mask("a", circle(14, 14, 9, ccw=True), inv=True, x=3))),
    # lottie-web's erosion also eats 3.5 into its composition-sized rectangle from the layer's
    # origin, which the spec's inversion does not have (D31): this layer draws away from it.
    shape_layer(5, "inverted square", [rect((24, 24), (28, 28)), fill((0.9, 0.2, 0.12))],
                k=ks(p=(26, 26)), hasMask=True, masksProperties=masks(
                    mask("a", poly([(18, 18), (18, 30), (30, 30), (30, 18)]), inv=True, x=-3.5))),
    backdrop(6, [(c, r) for r in range(2) for c in range(3)]),
])

# Animation: a mask path morphing from a square to a diamond, its opacity falling and its
# expansion growing, on a turning layer; checked on keyframes and between them.
DIAMOND = poly([(14, -2), (30, 14), (14, 30), (-2, 14)])
write("scene-mask-anim", [
    solid_layer(1, "morph", "#2648e6", 40, 40, k={
        "a": prop([20, 20]), "p": prop([30, 30]), "s": prop([100, 100]), "o": prop(100),
        "r": anim(kf(0, 0), kf(20, 45, last=True)),
    }, hasMask=True, masksProperties=masks(
        mask("a", anim(kf(0, [poly([(8, 8), (32, 8), (32, 32), (8, 32)])], EASE),
                       kf(20, [poly([(20, 2), (38, 20), (20, 38), (2, 20)])], last=True))),
    )),
    solid_layer(2, "fade", "#e6331f", 40, 40, k=ks(p=(55, 55)), hasMask=True,
                masksProperties=masks(
                    mask("a", circle(20, 20, 14), o=frames3(100, 30, 80)),
                    mask("s", circle(20, 20, 5), x=frames3(0, 4, 1)),
                )),
])

# A masked precomposition: the asset holds a masked solid and a shape; the precomposition
# layer, turned and scaled, intersects its clipped content with a circle in its own space.
tile = asset("tile", [
    solid_layer(1, "dots", "#33b24d", 60, 60, hasMask=True, masksProperties=masks(
        mask("a", circle(15, 15, 12)), mask("a", circle(45, 45, 12)), mask("s", circle(15, 15, 5)))),
    shape_layer(2, "bar", [rect((30, 30), (70, 14)), fill(BLUE)]),
])
write("scene-mask-precomp", [
    precomp_layer(1, "masked", "tile", 60, 60, k=ks(p=(50, 50), a=(30, 30), s=(130, 130), r=15),
                  hasMask=True, masksProperties=masks(mask("i", circle(30, 30, 26)))),
], assets=[tile])


# --- Track mattes (planning.md M5.5, D20, D32) ------------------------------------------------------


def cell(c, r, step=33):
    return (3 + step * c, 3 + step * r)


def matte_pair(ind, c, r, tt, source_shapes, color="#2648e6", source_extra=None, **extra):
    """A source (`td`) over a 28 x 28 solid at cell (`c`, `r`) matted by it with `tt`. The
    source is a shape layer in the cell's space."""
    x, y = cell(c, r)
    src = shape_layer(ind, f"matte {ind}", source_shapes, k=ks(p=(x, y)), td=1)
    src.update(source_extra or {})
    layer = solid_layer(ind + 1, f"matted {ind + 1}", color, 28, 28, k=ks(p=(x, y)), tt=tt)
    layer.update(extra)
    return [src, layer]


# Modes: alpha, inverted alpha and luma, each with a disc at full opacity and a ring at 50%
# (alpha), and for luma a grey ramp of four bars and a coloured disc. Inverted luma is left out:
# lottie-web has no code for it (D20 follows After Effects).
disc_ring = [group("disc", [ellipse((10, 10), (14, 14)), fill((1, 1, 1))]),
             group("ring", [ellipse((18, 18), (16, 16)), stroke((1, 1, 1), 4, o=50)])]
bars = [group(f"bar {i}", [rect((4 + 7 * i, 10), (6, 16)), fill((v, v, v))])
        for i, v in enumerate((0.2, 0.4, 0.6, 0.8))] + [
    group("red", [ellipse((7, 23), (8, 8)), fill((1, 0, 0))]),
    group("green", [ellipse((14, 23), (8, 8)), fill((0, 1, 0))]),
    group("blue", [ellipse((21, 23), (8, 8)), fill((0, 0, 1))])]
write("scene-matte-modes",
      matte_pair(1, 0, 0, 1, disc_ring)
      + matte_pair(3, 1, 0, 2, disc_ring)
      + matte_pair(5, 2, 0, 3, bars)
      + [backdrop(7, [(0, 0), (1, 0), (2, 0)])])

# Sources: `tp` naming a layer further up; a source parented to a turning null, with a mask;
# a source that moves and leaves its range at frame 15 (the matted square then disappears); a
# precomposition as the source; a matte inside a precomposition, between its own layers.
star_src = [star((14, 14), 13, 6, 5), fill((1, 1, 1))]
x0, y0 = cell(0, 0)
x1, y1 = cell(1, 0)
x2, y2 = cell(2, 0)
x3, y3 = cell(0, 1)
x4, y4 = cell(1, 1)
dots = asset("dots", [
    shape_layer(1, "dots", [group(f"dot {i}", [ellipse((6 + 8 * i, 6 + 8 * i), (9, 9)), fill((1, 1, 1))])
                            for i in range(3)]),
])
inside = asset("inside", [
    shape_layer(1, "src", [ellipse((14, 14), (22, 12)), fill((1, 1, 1))], td=1),
    solid_layer(2, "matted", "#33b24d", 28, 28, tt=1),
])
write("scene-matte-source", [
    # tp: layer 3 is matted by layer 1, past layer 2 (which draws itself).
    shape_layer(1, "tp source", star_src, k=ks(p=(x0, y0)), td=1),
    solid_layer(2, "between", "#f0c020", 10, 10, k=ks(p=(x0 + 18, y0 + 18))),
    solid_layer(3, "tp matted", "#2648e6", 28, 28, k=ks(p=(x0, y0)), tt=1, tp=1),
    # A parented, masked source.
    null_layer(4, "turner", {"a": prop([0, 0]), "p": prop([x1 + 14, y1 + 14]), "s": prop([100, 100]),
                             "o": prop(100), "r": anim(kf(0, 0), kf(20, 90, last=True))}),
    shape_layer(5, "parented source", [rect((0, 0), (24, 10)), fill((1, 1, 1))], parent=4, td=1,
                hasMask=True, masksProperties=masks(mask("s", circle(8, 0, 4)))),
    solid_layer(6, "parented matted", "#e6331f", 28, 28, k=ks(p=(x1, y1)), tt=1),
    # A moving source that ends at frame 15.
    shape_layer(7, "moving source", [ellipse((0, 0), (16, 16)), fill((1, 1, 1))], op=15, td=1, k={
        "a": prop([0, 0]), "s": prop([100, 100]), "r": prop(0), "o": prop(100),
        "p": anim(kf(0, [x2 + 6, y2 + 8]), kf(20, [x2 + 22, y2 + 20], last=True))}),
    solid_layer(8, "moving matted", "#2648e6", 28, 28, k=ks(p=(x2, y2)), tt=1),
    # A precomposition as the source.
    precomp_layer(9, "precomp source", "dots", 28, 28, k=ks(p=(x3, y3)), td=1),
    solid_layer(10, "precomp matted", "#e6331f", 28, 28, k=ks(p=(x3, y3)), tt=1),
    # A matte inside a precomposition.
    precomp_layer(11, "matte inside", "inside", 28, 28, k=ks(p=(x4, y4))),
    backdrop(12, [(0, 0), (1, 0), (2, 0), (0, 1), (1, 1)]),
], assets=[dots, inside])

# --- Trim paths (planning.md M5.6, D33) ---------------------------------------------------------
#
# Left out on purpose, where D33 follows the spec rather than lottie-web: hidden trims and hidden
# shapes, and a range of 0 to 100 with an offset (every offset below is paired with an end short
# of 100 or a start above 0).


def trim(s, e, o=None, m=1, name="Trim Paths 1"):
    def v(x):
        return x if isinstance(x, dict) else prop(x)
    return {"ty": "tm", "nm": name, "s": v(s), "e": v(e), "o": v(o if o is not None else 0), "m": m}


def three_shapes(y):
    """A clockwise square, ellipse and star in a row at height y."""
    return [rect((20, y), (24, 24)), ellipse((50, y), (26, 26)), star((80, y), 14, 6, 5)]


# Modes: simultaneous (top: each shape trimmed by the range) and individual (bottom: the three
# laid end to end in file order). The bottom star is drawn at 150% by its group but counts at
# its own length (lottie-web). Start 0, 0, 40 and end 5, 60, 100 at frames 0, 10, 20.
s_anim = frames3(0, 0, 40)
e_anim = frames3(5, 60, 100)
write("scene-trim-modes", [
    shape_layer(1, "simultaneous", three_shapes(25) + [
        trim(s_anim, e_anim, m=1), stroke(BLUE, 3, lc=1, lj=1)]),
    shape_layer(2, "individual", [
        rect((20, 70), (24, 24)), ellipse((50, 70), (26, 26)),
        group("big star", [star((0, 0), 9.33, 4, 5)], p=(80, 70), s=(150, 150)),
        trim(s_anim, e_anim, m=2), stroke(RED, 3, lc=1, lj=1)]),
])

# Offsets and wrapping, one per cell: a circle with round caps whose offset runs two turns
# (the range wraps past the start on the way); a square with butt caps and a negative offset;
# an open wave whose range wraps (two pieces); a star filled through an animated end (each
# trimmed piece is filled closed, as SVG fills open paths).
wave = path([(55, 70), (65, 60), (75, 80), (85, 60), (95, 70)], closed=False)
write("scene-trim-offset", [
    shape_layer(1, "circle", [ellipse((25, 25), (34, 34)),
                              trim(0, 30, anim(kf(0, 0), kf(29, 720, last=True))),
                              stroke(BLUE, 4, lc=2)]),
    shape_layer(2, "square", [rect((75, 25), (32, 32)),
                              trim(60, 90, anim(kf(0, -360), kf(29, 0, last=True))),
                              stroke(RED, 4, lc=1, lj=1)]),
    shape_layer(3, "wave", [wave, trim(10, 50, anim(kf(0, 0), kf(29, 300, last=True))),
                            stroke(GREEN, 3, lc=2, lj=2)]),
    shape_layer(4, "star fill", [star((25, 75), 18, 8, 5),
                                 trim(0, frames3(20, 80, 50), 30), fill(YELLOW),
                                 stroke(DARK, 1.5, lc=2, lj=2)]),
])

# Stacking: two trims in one group (the first applies first: 0-60, then 25-100 of that); a
# trim over a nested group that trims its own shape (the inner thin stroke draws on top of the
# outer wide one); a thin stroke between the shape and the trim (it is trimmed too) over a wide
# dashed one, dashed after trimming; a layer-level individual trim over two groups with their
# own strokes.
write("scene-trim-stack", [
    shape_layer(1, "stacked", [ellipse((25, 25), (34, 34)), trim(0, 60),
                               trim(frames3(25, 0, 25), 100), stroke(BLUE, 4, lc=1)]),
    shape_layer(2, "nested", [
        group("inner", [rect((75, 25), (32, 32)), trim(0, frames3(50, 100, 75)),
                        stroke(DARK, 2, lc=1, lj=1)]),
        trim(frames3(0, 30, 10), 80), stroke(YELLOW, 7, lc=1, lj=1)]),
    shape_layer(3, "paint before", [ellipse((25, 75), (30, 30)), stroke(GREEN, 2, lc=2),
                                    trim(0, frames3(30, 70, 45), 45),
                                    stroke(BLUE, 7, lc=1, dashes=[("d", 6), ("g", 4)])]),
    shape_layer(4, "layer trim", [
        group("left", [path([(55, 60), (95, 60)], closed=False), stroke(RED, 4, lc=1)]),
        group("right", [path([(55, 80), (95, 80)], closed=False), stroke(BLUE, 4, lc=1)]),
        trim(frames3(0, 25, 40), frames3(30, 75, 100), m=2)]),
])

# --- Repeater and round corners (planning.md M5.7, D34) ------------------------------------------
#
# Left out on purpose, where D34 departs from lottie-web: paints and individual trims after a
# repeater (lottie-web also covers the original shapes there), negative whole-number offsets
# (lottie-web puts two copies on one step), hidden repeaters, and vertices where the spec's
# corner rule and lottie-web's differ (a corner beside a curve, handles along a straight line).


def repeater(c, o=0, m=1, p=(0, 0), a=(0, 0), s=(100, 100), r=0, so=100, eo=100):
    def v(x):
        return x if isinstance(x, dict) else prop(x)
    return {"ty": "rp", "nm": "Repeater 1", "c": v(c), "o": v(o), "m": m,
            "tr": {"ty": "tr", "p": v(list(p) if isinstance(p, tuple) else p), "a": prop(list(a)),
                   "s": v(list(s) if isinstance(s, tuple) else s), "r": v(r), "so": v(so),
                   "eo": v(eo)}}


def round_corners(r):
    return {"ty": "rd", "nm": "Round Corners 1", "r": r if isinstance(r, dict) else prop(r)}


# Repeaters, one per cell: five petals turned around the centre with fading opacity and a
# rotation that grows; overlapping squares stepping and shrinking, below each other (m 2: the
# last copy on top, with the start opacity); a copy count growing from 1 to 6 (fractional
# counts round up) with an offset moving the row along; turned copies under a trim after the
# repeater, which trims each copy (the stroke is inside the copies, so it is drawn trimmed).
# Nested and stacked repeaters are left out too: lottie-web clones an inner repeater's copies
# along with it (D34).
petal = [ellipse((0, -10), (7, 14)), fill(BLUE), stroke(DARK, 1, lc=2, lj=2)]
write("scene-repeater", [
    shape_layer(1, "petals", [
        group("flower", petal + [repeater(5, r=frames3(72, 60, 72), so=100, eo=30)], p=(25, 25))]),
    shape_layer(2, "below", [
        group("squares", [rect((0, 0), (16, 16)), fill(RED), stroke(DARK, 1, lc=2, lj=2),
                          repeater(4, m=2, p=(6, 4), s=(88, 88), so=100, eo=35)], p=(66, 16))]),
    shape_layer(3, "growing", [
        group("row", [ellipse((0, 0), (6, 6)), fill(GREEN),
                      repeater(anim(kf(0, 1), kf(20, 6, last=True)), o=frames3(0, 1, 0.5),
                               p=(7, 0))], p=(8, 75))]),
    shape_layer(4, "trimmed", [
        group("row", [rect((0, 0), (7, 7)), stroke(YELLOW, 2, lc=1, lj=1),
                      repeater(3, p=(11, 4), r=10),
                      trim(0, frames3(40, 100, 70))], p=(64, 66))]),
])

# Round corners: a square whose radius grows from 0 to 12 and beyond half a side (the cut stops
# at the middle); a star with sharp points; an open zig-zag (its ends stay); a triangle and a
# thin rectangle (cut at half its width) in a group, rounded from outside the group.
zigzag = path([(55, 72), (63, 58), (71, 86), (79, 58), (87, 86), (95, 72)], closed=False)
triangle = path([(14, 88), (26, 60), (38, 88)])
write("scene-round-corners", [
    shape_layer(1, "square", [rect((25, 25), (30, 30)), round_corners(anim(kf(0, 0), kf(20, 18, last=True))),
                              fill(BLUE), stroke(DARK, 2, lc=2, lj=1)]),
    shape_layer(2, "star", [star((75, 25), 18, 8, 5), round_corners(frames3(2, 6, 4)),
                            fill(YELLOW), stroke(DARK, 1.5, lc=2, lj=1)]),
    shape_layer(3, "zigzag", [zigzag, round_corners(5), stroke(GREEN, 3, lc=1, lj=1)]),
    shape_layer(4, "group", [group("shapes", [triangle, rect((40, 74), (6, 20)),
                                              fill(RED)]),
                             round_corners(frames3(3, 8, 5))]),
])

# Images (M7.4): our own pictures, drawn here with Pillow (only this script needs it) and
# written to tests/fixtures/images/ for the decoder tests, then embedded as data URLs. `checker`
# has opaque, half and fully transparent cells; `photo` is a smooth JPEG; `badge` a lossless
# WebP with alpha.
import base64
import io

from PIL import Image, ImageDraw

IMAGES = os.path.join(OUT, "images")
os.makedirs(IMAGES, exist_ok=True)


def checker_image():
    im = Image.new("RGBA", (16, 12), (0, 0, 0, 0))
    px = im.load()
    for y in range(12):
        for x in range(16):
            c, r = x // 4, y // 4
            colour = [(230, 51, 38), (38, 77, 230), (51, 178, 77), (242, 204, 26)][(c + r) % 4]
            alpha = [255, 255, 128, 0][(c * 3 + r) % 4]
            px[x, y] = colour + (alpha,)
    return im


def photo_image():
    im = Image.new("RGB", (24, 16))
    px = im.load()
    for y in range(16):
        for x in range(24):
            px[x, y] = (40 + x * 8, 60 + y * 10, 200 - x * 5)
    return im


def badge_image():
    im = Image.new("RGBA", (16, 16), (0, 0, 0, 0))
    d = ImageDraw.Draw(im)
    d.ellipse((1, 1, 14, 14), fill=(38, 77, 230, 255))
    d.rectangle((5, 5, 10, 10), fill=(242, 204, 26, 160))
    return im


def save(im, name, fmt, **opts):
    buf = io.BytesIO()
    im.save(buf, fmt, **opts)
    data = buf.getvalue()
    with open(os.path.join(IMAGES, name), "wb") as f:
        f.write(data)
    return data


CHECKER = save(checker_image(), "checker.png", "PNG")
PHOTO = save(photo_image(), "photo.jpg", "JPEG", quality=92)
BADGE = save(badge_image(), "badge.webp", "WEBP", lossless=True)
# Decoder cases: grey, grey with alpha, a palette with transparency, 16-bit grey, an RGB WebP.
save(checker_image().convert("L"), "grey.png", "PNG")
save(checker_image().convert("LA"), "grey-alpha.png", "PNG")
save(checker_image().convert("P"), "palette.png", "PNG", transparency=0)
# 16-bit grey: each 8-bit value v as v * 257, so its high byte is v again.
save(checker_image().convert("L").convert("I").point(lambda v: v * 257).convert("I;16"),
     "grey16.png", "PNG")
save(photo_image(), "photo-lossless.webp", "WEBP", lossless=True)


def image_asset(id_, data, mime, w, h, pr=None):
    a = {"id": id_, "w": w, "h": h, "u": "",
         "p": f"data:{mime};base64," + base64.b64encode(data).decode(), "e": 1}
    if pr is not None:
        a["pr"] = pr
    return a


def image_layer(ind, name, ref, k=None, **extra):
    layer = {"ddd": 0, "ind": ind, "ty": 2, "nm": name, "refId": ref, "ip": 0, "op": 30,
             "st": 0, "sr": 1, "bm": 0, "ks": k or ks()}
    layer.update(extra)
    return layer


# Formats and transforms: the PNG at its own size on whole pixels, the JPEG scaled by 1.5,
# the WebP turned by 30 degrees and scaling up over the frames, over a grey backdrop that shows
# through the PNG's transparent cells.
write("scene-image", [
    image_layer(1, "png", "checker", k=ks(p=(8, 8))),
    image_layer(2, "jpeg", "photo", k=ks(p=(46, 6), s=(150, 150))),
    image_layer(3, "webp", "badge", k={**ks(p=(50, 70), a=(8, 8), r=30),
                                       "s": anim(kf(0, [150, 150]), kf(20, [250, 250], last=True))}),
    solid_layer(4, "backdrop", "#bfbfbf", 100, 100),
], assets=[
    image_asset("checker", CHECKER, "image/png", 16, 12),
    image_asset("photo", PHOTO, "image/jpeg", 24, 16),
    image_asset("badge", BADGE, "image/webp", 16, 16),
])

# `pr`: the 16 x 12 checker in 40 x 40 boxes: default (xMidYMid meet), xMinYMax slice, none
# (stretched), xMaxYMin meet.
fits = [None, "xMinYMax slice", "none", "xMaxYMin meet"]
write("scene-image-fit", [
    image_layer(i + 1, f"fit {i}", f"checker {i}", k=ks(p=(6 + 48 * (i % 2), 6 + 48 * (i // 2))))
    for i in range(4)
] + [solid_layer(5, "backdrop", "#bfbfbf", 100, 100)], assets=[
    image_asset(f"checker {i}", CHECKER, "image/png", 40, 40, pr) for i, pr in enumerate(fits)
])

# Masks and mattes: the photo scaled 3x under a circle mask, and the badge scaled 2.5x under an
# alpha matte of a star.
write("scene-image-masked", [
    image_layer(1, "masked", "photo", k=ks(p=(4, 4), s=(180, 300)), hasMask=True,
                masksProperties=masks(mask("a", circle(12, 8, 7)))),
    shape_layer(2, "star", [star((70, 70), 26, 12, 5), fill((1, 1, 1))], td=1),
    image_layer(3, "matted", "badge", k=ks(p=(50, 50), s=(250, 250)), tt=1),
    solid_layer(4, "backdrop", "#bfbfbf", 100, 100),
], assets=[
    image_asset("photo", PHOTO, "image/jpeg", 24, 16),
    image_asset("badge", BADGE, "image/webp", 16, 16),
])

# Containers (M7.7): our own `.tgs` and dotLottie files, written deterministically (no
# timestamps) into tests/fixtures/containers/.
import gzip
import zipfile

CONTAINERS = os.path.join(OUT, "containers")
os.makedirs(CONTAINERS, exist_ok=True)


def doc(name, layers, w=100, h=100, assets=(), op=30, fr=30, **extra):
    d = {"v": "5.7.4", "fr": fr, "ip": 0, "op": op, "w": w, "h": h, "nm": name, "ddd": 0,
         "assets": list(assets), "layers": layers}
    d.update(extra)
    return json.dumps(d, separators=(",", ":")).encode()


# A sticker in Telegram's profile: 512 x 512, 60 fps, 3 s, `tgs: 1`; a star turning and a disc
# moving and fading.
sticker = doc("sticker", [
    shape_layer(1, "star", [star((0, 0), 150, 70, 5), fill(YELLOW), stroke(DARK, 12, lc=2, lj=2)],
                k={**ks(p=(256, 256)), "r": anim(kf(0, 0), kf(180, 144, last=True))}, op=180),
    shape_layer(2, "disc", [ellipse((0, 0), (120, 120)), fill(BLUE)],
                k={**ks(), "p": anim(kf(0, [100, 400]), kf(90, [412, 400]), kf(180, [100, 400], last=True)),
                   "o": anim(kf(0, 100), kf(90, 30), kf(180, 100, last=True))}, op=180),
], w=512, h=512, op=180, fr=60, tgs=1)
with open(os.path.join(CONTAINERS, "sticker.tgs"), "wb") as f:
    f.write(gzip.compress(sticker, mtime=0))


def archive(name, files):
    with zipfile.ZipFile(os.path.join(CONTAINERS, name), "w") as z:
        for path, data, method in files:
            info = zipfile.ZipInfo(path, (1980, 1, 1, 0, 0, 0))
            info.compress_type = method
            z.writestr(info, data)


D, S = zipfile.ZIP_DEFLATED, zipfile.ZIP_STORED
basic = open(os.path.join(OUT, "scene-basic.json"), "rb").read()


def with_external(asset_id, data, mime, w, h, u, p):
    return {"id": asset_id, "w": w, "h": h, "u": u, "p": p, "e": 0}


# Version 1: two animations (the second shown first), the checker as an image file in images/.
photo_v1 = doc("photo", [image_layer(1, "png", "checker", k=ks(p=(10, 10), s=(400, 400))),
                         solid_layer(2, "backdrop", "#bfbfbf", 100, 100)],
               assets=[with_external("checker", CHECKER, "image/png", 16, 12, "/images/", "checker.png")])
archive("v1.lottie", [
    ("manifest.json", json.dumps({"version": "1", "generator": "make_fixtures.py",
                                  "animations": [{"id": "basic"}, {"id": "photo", "loop": True}],
                                  "activeAnimationId": "photo"}).encode(), D),
    ("animations/basic.json", basic, D),
    ("animations/photo.json", photo_v1, D),
    ("images/checker.png", CHECKER, S),
])

# Version 2: a/ and i/, the WebP badge named by file name only, an empty themes list.
badge_v2 = doc("badge", [image_layer(1, "webp", "badge", k={**ks(p=(50, 50), a=(8, 8)),
                                                             "r": anim(kf(0, 0), kf(30, 90, last=True)),
                                                             "s": prop([400, 400])}),
                         solid_layer(2, "backdrop", "#bfbfbf", 100, 100)],
               assets=[with_external("badge", BADGE, "image/webp", 16, 16, "", "badge.webp")])
archive("v2.lottie", [
    ("manifest.json", json.dumps({"version": "2", "generator": "make_fixtures.py",
                                  "animations": [{"id": "basic"}, {"id": "badge"}],
                                  "themes": [], "initial": {"animation": "badge"}}).encode(), D),
    ("a/basic.json", basic, D),
    ("a/badge.json", badge_v2, D),
    ("i/badge.webp", BADGE, S),
])

print("wrote fixtures to", os.path.normpath(OUT))
