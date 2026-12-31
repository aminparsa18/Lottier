// Lottier's demo page (planning.md M8.4): `cargo xtask wasm --serve` serves it with the package
// in ./lottier/ and a few fixtures in ./samples/.
import { init, loadAnimation, openDotLottie, version } from "./lottier/lottier.js";

const $ = (id) => document.getElementById(id);
const canvas = $("canvas");
const ctx = canvas.getContext("2d");
const SAMPLES = ["scene-anim-shapes.json", "scene-image.json", "sticker.tgs", "v1.lottie"];

let anim = null; // the Animation shown
let archive = null; // the open dotLottie archive, if any
let playing = true;
let frame = 0;
let last = 0; // time of the last animation tick
let files = new Map(); // dropped files by name, for external images

await init();
$("version").textContent = `lottier ${version()}`;
for (const s of SAMPLES) $("samples").add(new Option(s, s));

function showError(e) {
  $("error").textContent = e ? String(e.message ?? e) : "";
}

function list(title, items) {
  if (!items.length) return "";
  const li = items.map((i) => `<li>${i.replace(/[&<]/g, (c) => (c === "&" ? "&amp;" : "&lt;"))}</li>`);
  return `<p>${title}</p><ul>${li.join("")}</ul>`;
}

function show(next) {
  anim?.free();
  anim = next;
  frame = anim.inPoint;
  const f = $("frame");
  Object.assign(f, { min: anim.inPoint, max: Math.max(anim.inPoint, anim.outPoint - 0.01), value: frame, disabled: false });
  $("play").disabled = false;
  $("info").innerHTML = `
    <dt>Size</dt><dd>${anim.width} × ${anim.height}</dd>
    <dt>Frames</dt><dd>${anim.inPoint}–${anim.outPoint} at ${anim.frameRate} fps</dd>
    <dt>Render</dt><dd id="time">–</dd>`;
  $("report").innerHTML =
    list("Markers", anim.markers.map((m) => `${m.name}: ${m.start} + ${m.duration}`)) +
    list("Not rendered (unsupported)", anim.unsupported) +
    list("Warnings", anim.warnings);
  draw(true);
}

function draw(full) {
  if (!anim) return;
  const size = +$("size").value;
  if (canvas.width !== size) canvas.width = canvas.height = size;
  const t0 = performance.now();
  const { imageData, dirty } = anim.renderImageData(frame, size, size);
  const ms = performance.now() - t0;
  // Only the part that changed (the whole canvas after a resize or when outlining).
  const all = full || $("show-dirty").checked;
  if (all) ctx.putImageData(imageData, 0, 0);
  else ctx.putImageData(imageData, 0, 0, dirty.x, dirty.y, dirty.width, dirty.height);
  if ($("show-dirty").checked && dirty.width > 0) {
    ctx.strokeStyle = "#f0f";
    ctx.strokeRect(dirty.x + 0.5, dirty.y + 0.5, dirty.width - 1, dirty.height - 1);
  }
  $("frame-label").textContent = frame.toFixed(2);
  $("frame").value = frame;
  const time = $("time");
  if (time) time.textContent = `${ms.toFixed(2)} ms, dirty ${dirty.width} × ${dirty.height}`;
}

function tick(now) {
  if (anim && playing) {
    const dt = last ? (now - last) / 1000 : 0;
    const span = anim.outPoint - anim.inPoint;
    frame = span > 0 ? anim.inPoint + ((frame - anim.inPoint + dt * anim.frameRate) % span) : anim.inPoint;
    draw(false);
  }
  last = now;
  requestAnimationFrame(tick);
}
requestAnimationFrame(tick);

async function open(name, bytes) {
  showError(null);
  archive?.free();
  archive = null;
  $("animations-row").hidden = true;
  try {
    if (name.endsWith(".lottie")) {
      archive = openDotLottie(bytes);
      const select = $("animations");
      select.replaceChildren(...archive.ids.map((id) => new Option(id, id)));
      select.value = archive.initialId;
      $("animations-row").hidden = archive.ids.length < 2;
      show(archive.load(archive.initialId));
    } else {
      show(
        await loadAnimation(bytes, {
          // External images: from the files dropped with the animation, by name.
          resolveImage: async (dir, file) => {
            const f = files.get(file);
            return f ? new Uint8Array(await f.arrayBuffer()) : null;
          },
        }),
      );
    }
  } catch (e) {
    showError(e);
  }
}

async function openFiles(list) {
  files = new Map([...list].map((f) => [f.name, f]));
  const main = [...list].find((f) => /\.(json|tgs|lottie)$/i.test(f.name));
  if (!main) return showError("no .json, .tgs or .lottie file among them");
  await open(main.name, new Uint8Array(await main.arrayBuffer()));
}

$("file").addEventListener("change", (e) => openFiles(e.target.files));
$("samples").addEventListener("change", async (e) => {
  const name = e.target.value;
  if (!name) return;
  files = new Map();
  const res = await fetch(`samples/${name}`);
  await open(name, new Uint8Array(await res.arrayBuffer()));
});
$("animations").addEventListener("change", (e) => {
  try {
    show(archive.load(e.target.value));
  } catch (err) {
    showError(err);
  }
});
$("play").addEventListener("click", () => {
  playing = !playing;
  $("play").textContent = playing ? "Pause" : "Play";
});
$("frame").addEventListener("input", (e) => {
  playing = false;
  $("play").textContent = "Play";
  frame = +e.target.value;
  draw(false);
});
$("size").addEventListener("change", () => draw(true));
$("show-dirty").addEventListener("change", () => draw(true));

const stage = $("stage");
stage.addEventListener("dragover", (e) => {
  e.preventDefault();
  stage.classList.add("drag");
});
stage.addEventListener("dragleave", () => stage.classList.remove("drag"));
stage.addEventListener("drop", (e) => {
  e.preventDefault();
  stage.classList.remove("drag");
  openFiles(e.dataTransfer.files);
});
