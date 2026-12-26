# Golden reference renderer

`render.mjs` renders lottie-web reference images for `cargo xtask golden --update`
(planning.md §5, D21): lottie-web 5.13.0's SVG renderer in headless Chromium through
Playwright, with versions pinned by `package-lock.json`.

Only needed to make or remake references. Comparing (`cargo xtask golden`, also run in CI)
reads the committed PNGs in `tests/golden/refs/` and needs no Node.

Setup, once:

```sh
cd tools/golden
npm ci
npx playwright install chromium-headless-shell
```

Then, from the workspace root:

```sh
cargo xtask golden --update              # every case in tests/golden/manifest.toml
cargo xtask golden --update scene-basic  # only these cases (file stems)
```

For the corpus (planning.md M5.2, D27), after `cargo xtask corpus`:

```sh
cargo xtask golden --corpus --update     # missing references, into corpus/cache/golden/
```

Corpus references are not committed. lottie-web's errors on a corpus file are kept in a `.err`
file beside its reference instead of failing the run; each job has a 30 s timeout.

Review the new PNGs before committing them: they define what "correct" means.
