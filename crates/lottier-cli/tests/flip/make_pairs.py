# Generates FLIP test pairs (64x64 sRGB PNGs) and NVIDIA's flip-evaluator means for them.
import sys, json, numpy as np
from PIL import Image
import flip_evaluator as flip
out = sys.argv[1]
W = 64
yy, xx = np.mgrid[0:W, 0:W].astype(np.float64)
rng = np.random.default_rng(7)
def disc(cx, cy, r, aa=1.0):
    d = np.sqrt((xx + 0.5 - cx) ** 2 + (yy + 0.5 - cy) ** 2)
    return np.clip((r - d) / aa + 0.5, 0, 1)
def comp(bg, fg, cov):
    return bg[None, None, :] * (1 - cov[..., None]) + fg[None, None, :] * cov[..., None]
white = np.array([1.0, 1, 1]); red = np.array([0.9, 0.2, 0.1]); blue = np.array([0.1, 0.2, 0.9])
pairs = {
  "same": (comp(white, red, disc(32, 32, 20)), comp(white, red, disc(32, 32, 20))),
  "solid": (np.full((W, W, 3), 0.5), np.full((W, W, 3), 0.55)),
  "colour": (np.full((W, W, 3), [0.8, 0.3, 0.2]), np.full((W, W, 3), [0.2, 0.3, 0.8])),
  "shifted-disc": (comp(white, red, disc(32, 32, 20)), comp(white, red, disc(32.6, 32.3, 20))),
  "softer-edge": (comp(white, blue, disc(30, 34, 18)), comp(white, blue, disc(30, 34, 18, 2.5))),
  "gradient-noise": (np.repeat((xx / 63)[..., None], 3, 2),
                     np.clip(np.repeat((xx / 63)[..., None], 3, 2) + rng.normal(0, 0.03, (W, W, 3)), 0, 1)),
  "checker": (np.repeat((((xx // 4 + yy // 4) % 2))[..., None], 3, 2) * 0.8 + 0.1,
              np.full((W, W, 3), 0.5)),
}
res = {}
for name, (a, b) in pairs.items():
    a8 = np.round(a * 255).astype(np.uint8); b8 = np.round(b * 255).astype(np.uint8)
    Image.fromarray(a8).save(f"{out}/{name}-ref.png"); Image.fromarray(b8).save(f"{out}/{name}-test.png")
    _, mean, params = flip.evaluate(f"{out}/{name}-ref.png", f"{out}/{name}-test.png", "LDR")
    res[name] = float(mean)
print(json.dumps(res, indent=1)); print(params)
