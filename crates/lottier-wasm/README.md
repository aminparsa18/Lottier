# lottier

[Lottier](https://github.com/aminparsa18/Lottier), a Lottie animation renderer written in Rust,
compiled to WebAssembly. It reads `.json`, Telegram `.tgs` and dotLottie `.lottie` files and
renders any frame into pixels, matching lottie-web's output, with no DOM and no global state.

```js
import { init, loadAnimation } from "lottier";

await init(); // loads lottier_wasm_bg.wasm beside lottier.js
const bytes = new Uint8Array(await (await fetch("anim.json")).arrayBuffer());
const anim = await loadAnimation(bytes, {
  // External image files, if the animation names any: return bytes or null.
  resolveImage: async (dir, name) => new Uint8Array(await (await fetch(dir + name)).arrayBuffer()),
});

const ctx = canvas.getContext("2d");
function draw(frame) {
  const { imageData, dirty } = anim.renderImageData(frame, canvas.width, canvas.height);
  ctx.putImageData(imageData, 0, 0, dirty.x, dirty.y, dirty.width, dirty.height);
}
```

- `loadAnimation(bytes, { resolveImage, limits })`: limits on what an untrusted file may hold
  (`{ layers: 1000, imagePixels: 1 << 22, ... }`); a bad file throws with its byte offset and
  JSON path.
- `Animation`: `width`, `height`, `frameRate`, `inPoint`, `outPoint`, `frameCount`, `markers`,
  `unsupported` (features it cannot render, such as text), `warnings`; `render(frame, w, h)`
  gives RGBA pixels viewing the module's memory (no copy) and the dirty rectangle;
  `renderImageData` the same as `ImageData`. Call `free()` when done.
- `openDotLottie(bytes)`: an archive's animation `ids`, `initialId`, `load(id)`.
- Node and workers: `initSync(bytesOfTheWasmFile)`.

Built by `cargo xtask wasm` in the repository; `cargo xtask wasm --serve` runs the demo page.
MIT licence.
