# Extracts every property of the reader prototype's types from the corpus, one compact JSON
# value per line, for benches/reader_proto.rs:
#   python3 crates/lottier-format/benches/reader_proto_snippets.py <files.txt> <out-dir>
# files.txt lists corpus files (one path per line), e.g. every manifest file after
# `cargo xtask corpus`.
import json, os, sys
files, outdir = sys.argv[1], sys.argv[2]
os.makedirs(outdir, exist_ok=True)
out = {t: open(os.path.join(outdir, f"{t}.jsonl"), "w") for t in ("f32", "vec2", "vector", "bezier")}
counts = dict.fromkeys(out, 0)
def emit(t, v):
    if isinstance(v, (dict, list, int, float)) and not isinstance(v, bool):
        if isinstance(v, dict) and "k" not in v: return
        out[t].write(json.dumps(v, separators=(",", ":")) + "\n"); counts[t] += 1
TR = {"a": "vec2", "s": "vec2", "r": "f32", "rz": "f32", "o": "f32", "sk": "f32", "sa": "f32"}
SHAPE_F32 = {"o","w","h","os","ir","is","pt","sk","sa","rx","ry","rz","ml2"}
SHAPE_VEC = {"s","e","c","a","or","r"}
def transform(t):
    if not isinstance(t, dict): return
    for k, ty in TR.items():
        if k in t: emit(ty, t[k])
    p = t.get("p")
    if isinstance(p, dict) and "k" in p and not p.get("s"): emit("vec2", p)
def shapes(items):
    for it in items if isinstance(items, list) else []:
        if not isinstance(it, dict): continue
        ty = it.get("ty")
        if ty == "tr": transform(it); continue
        if ty == "gr": shapes(it.get("it")); continue
        if ty == "sh" and "ks" in it: emit("bezier", it["ks"])
        for k, v in it.items():
            if k in SHAPE_F32: emit("f32", v)
            elif k in SHAPE_VEC and not (ty == "fl" and k == "r"): emit("vector", v)
def layers(ls):
    for l in ls if isinstance(ls, list) else []:
        if not isinstance(l, dict): continue
        transform(l.get("ks"))
        for m in l.get("masksProperties") or []:
            if isinstance(m, dict):
                if "pt" in m: emit("bezier", m["pt"])
                for k in ("o", "x"):
                    if k in m: emit("f32", m[k])
        shapes(l.get("shapes"))
for path in open(files).read().splitlines():
    try: d = json.load(open(path, encoding="utf-8"))
    except Exception: continue
    if not isinstance(d, dict): continue
    layers(d.get("layers"))
    for a in d.get("assets") or []:
        if isinstance(a, dict): layers(a.get("layers"))
print(counts)
