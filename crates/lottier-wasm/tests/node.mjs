// The npm package under Node (planning.md M8.4), run by `cargo xtask wasm --test`:
//   node crates/lottier-wasm/tests/node.mjs <package dir> <fixtures dir> <case>...
// Each case is `file@frame@width@height`. Prints one JSON line per case (the FNV-1a hash of the
// premultiplied pixels and the dirty rectangles of two frames in a row), which the xtask compares
// with the native renderer's. Also checks the API around rendering and exits non-zero on failure.

import { readFileSync } from "node:fs";
import { join } from "node:path";
import { pathToFileURL } from "node:url";
import assert from "node:assert/strict";

const [pkg, fixtures, ...cases] = process.argv.slice(2);
const lottier = await import(pathToFileURL(join(pkg, "lottier.js")).href);
lottier.initSync(readFileSync(join(pkg, "lottier_wasm_bg.wasm")));

function fnv(bytes) {
  let h = 0xcbf29ce484222325n;
  for (const b of bytes) h = BigInt.asUintN(64, (h ^ BigInt(b)) * 0x100000001b3n);
  return h.toString(16);
}

const read = (f) => readFileSync(join(fixtures, f));
const images = (dir, name) => {
  try {
    return readFileSync(join(fixtures, "images", name));
  } catch {
    return null;
  }
};

// Each case: the first frame, then the frame asked for, as the native side renders them.
for (const c of cases) {
  const [file, frame, w, h] = c.split("@");
  const bytes = read(file);
  const anim = await lottier.loadAnimation(bytes, { resolveImage: images });
  const first = anim.render(anim.inPoint, +w, +h, { premultiplied: true }).dirty;
  const { pixels, dirty } = anim.render(+frame, +w, +h, { premultiplied: true });
  console.log(JSON.stringify({ case: c, hash: fnv(pixels), first, dirty }));
  anim.free();
}

// The API around rendering.
assert.match(lottier.version(), /^\d+\.\d+\.\d+/);
await assert.rejects(lottier.loadAnimation(new Uint8Array([123, 1])), /byte|JSON/);
await assert.rejects(
  lottier.loadAnimation(read("scene-basic.json"), { limits: { layers: 0 } }),
  /layers/,
);
await assert.rejects(lottier.loadAnimation(read("scene-basic.json"), { limits: { nope: 1 } }), /unknown limit/);
await assert.rejects(lottier.loadAnimation(read("scene-basic.json"), { limits: { layers: 1.5 } }), /not a valid value/);

const markers = await lottier.loadAnimation(read("markers.json"));
assert.deepEqual(markers.markers, [
  { name: "intro", start: 0, duration: 30 },
  { name: "loop", start: 30, duration: 30 },
]);
markers.free();

const text = await lottier.loadAnimation(read("layer-text.json"));
assert.ok(text.unsupported.includes("text-layer"));
text.free();

// External images: asked once with the asset's directory and name; without them, a warning.
const asked = [];
const ext = await lottier.loadAnimation(read("layer-image-external.json"), {
  resolveImage: async (dir, name) => {
    asked.push([dir, name]);
    return read("images/checker.png");
  },
});
assert.deepEqual(asked, [["images/", "img_0.png"]]);
assert.deepEqual(ext.warnings, []);
const withImage = fnv(ext.render(0, 50, 50).pixels);
ext.free();
const missing = await lottier.loadAnimation(read("layer-image-external.json"));
assert.equal(missing.warnings.length, 1);
assert.notEqual(fnv(missing.render(0, 50, 50).pixels), withImage);
missing.free();

// Straight alpha: the premultiplied pixels divided by alpha.
const anim = await lottier.loadAnimation(read("scene-gradient-radial.json"));
const pre = Uint8Array.from(anim.render(10, 40, 40, { premultiplied: true }).pixels);
const { pixels: straight, dirty } = anim.render(10, 40, 40);
assert.deepEqual(dirty, { x: 0, y: 0, width: 40, height: 40 }, "a change of alpha mode redraws all");
for (let i = 0; i < pre.length; i += 4) {
  const a = pre[i + 3];
  for (let c = 0; c < 3; c++) {
    const want = a === 0 || a === 255 ? pre[i + c] : Math.min(255, Math.floor((pre[i + c] * 255 + (a >> 1)) / a));
    assert.equal(straight[i + c], want);
  }
}
anim.free();

// dotLottie: ids, the initial animation, each one loading.
const archive = lottier.openDotLottie(read("containers/v1.lottie"));
assert.deepEqual(archive.ids, ["basic", "photo"]);
assert.equal(archive.initialId, "photo");
for (const id of archive.ids) archive.load(id).free();
assert.throws(() => archive.load("none"), /not in the dotLottie archive/);
archive.free();
assert.throws(() => lottier.openDotLottie(read("scene-basic.json")), /./);

console.log(JSON.stringify({ api: "ok" }));
