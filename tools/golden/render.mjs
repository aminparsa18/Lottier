// Renders lottie-web reference images (planning.md D21), called by `cargo xtask golden --update`.
//
// Usage: node render.mjs <jobs.json>
// jobs.json: [{ "input": "<file.json>", "frame": 0, "width": 100, "height": 100,
//               "output": "<file.png>", "error_file": "<file.err>" (optional) }, ...]
//
// Each job loads the animation with lottie-web's SVG renderer (the reference, not the canvas
// renderer) into a width x height container, stops at `frame` and screenshots the container
// with a transparent background (straight-alpha PNG). Chromium runs headless with an sRGB
// colour profile, so colours are not managed for the display. Every job loads its file afresh,
// so a reference does not depend on which frames were rendered before it.
//
// lottie-web errors (an exception while building or drawing) would leave a blank or partial
// reference. lottie-web catches the exceptions it meets while rendering a frame
// (`AnimationItem.renderFrame`) and only fires an `error` event, so those are collected from the
// event too (planning.md M5.8). Without `error_file` they fail the run (our own fixtures must render cleanly);
// with it, they are written there and the run goes on (corpus files, planning.md M5.2), and a
// clean render removes a stale one. A job that takes longer than TIMEOUT_MS (an expression
// that never returns, say) is an error too, and gets a fresh page.

import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { chromium } from 'playwright';

const TIMEOUT_MS = 30000;

const here = path.dirname(fileURLToPath(import.meta.url));
const lottieJs = fs.readFileSync(
  path.join(here, 'node_modules/lottie-web/build/player/lottie_svg.min.js'),
  'utf8',
);

const jobsPath = process.argv[2];
if (!jobsPath) {
  console.error('usage: node render.mjs <jobs.json>');
  process.exit(2);
}
const jobs = JSON.parse(fs.readFileSync(jobsPath, 'utf8'));

const browser = await chromium.launch({
  args: ['--force-color-profile=srgb', '--disable-lcd-text', '--font-render-hinting=none'],
});

let errors = [];

async function newPage() {
  const page = await browser.newPage({ deviceScaleFactor: 1, viewport: { width: 64, height: 64 } });
  await page.setContent(
    '<!doctype html><html><head><style>html,body{margin:0;padding:0;background:transparent}' +
      '#c{overflow:hidden}</style></head><body><div id="c"></div></body></html>',
  );
  await page.addScriptTag({ content: lottieJs });
  page.on('pageerror', (e) => errors.push(String(e)));
  page.on('console', (m) => {
    if (m.type() === 'error') errors.push(m.text());
  });
  return page;
}

function show(page, job, data) {
  return page.evaluate(
    ({ data, width, height, frame }) =>
      new Promise((resolve, reject) => {
        // Errors lottie-web caught itself while rendering; resolved with the job.
        const caught = [];
        if (window.anim) window.anim.destroy();
        const c = document.getElementById('c');
        c.innerHTML = '';
        c.style.width = `${width}px`;
        c.style.height = `${height}px`;
        const anim = lottie.loadAnimation({
          container: c,
          renderer: 'svg',
          loop: false,
          autoplay: false,
          animationData: data,
          rendererSettings: { preserveAspectRatio: 'xMidYMid meet' },
        });
        window.anim = anim;
        anim.addEventListener('error', (e) => {
          const why = (e && e.nativeError && (e.nativeError.stack || e.nativeError.message)) || e;
          caught.push(`lottie-web caught at frame ${e && e.currentTime}: ${why}`);
        });
        const stop = () => {
          // `goToAndStop` counts from the animation's first frame: lottie-web renders
          // `frame + firstFrame`, with `firstFrame = Math.round(ip)` (`AnimationItem`). Jobs give
          // composition frames, so take it off.
          const first = Math.round(Number(data.ip)) || 0;
          anim.goToAndStop(frame - first, true);
          // Two animation frames: the SVG has been laid out and painted.
          requestAnimationFrame(() => requestAnimationFrame(() => resolve(caught)));
        };
        anim.addEventListener('data_failed', () => reject(new Error('data_failed')));
        if (anim.isLoaded) stop();
        else anim.addEventListener('DOMLoaded', stop);
      }),
    { data, width: job.width, height: job.height, frame: job.frame },
  );
}

function withTimeout(promise) {
  let timer;
  const timeout = new Promise((_, reject) => {
    timer = setTimeout(() => reject(new Error(`timed out after ${TIMEOUT_MS} ms`)), TIMEOUT_MS);
  });
  return Promise.race([promise, timeout]).finally(() => clearTimeout(timer));
}

try {
  let page = await newPage();
  let failed = 0;
  for (const job of jobs) {
    errors = [];
    let fresh = false;
    try {
      const data = JSON.parse(fs.readFileSync(job.input, 'utf8'));
      await page.setViewportSize({ width: job.width, height: job.height });
      errors.push(...(await withTimeout(show(page, job, data))));
      fs.mkdirSync(path.dirname(job.output), { recursive: true });
      await page.locator('#c').screenshot({ path: job.output, omitBackground: true });
    } catch (e) {
      errors.push(String(e));
      fresh = true;
      // No screenshot: leave no stale reference behind.
      fs.rmSync(job.output, { force: true });
    }
    console.log(`${job.output}`);
    if (job.error_file) {
      if (errors.length) {
        fs.mkdirSync(path.dirname(job.error_file), { recursive: true });
        fs.writeFileSync(job.error_file, errors.join('\n') + '\n');
      } else {
        fs.rmSync(job.error_file, { force: true });
      }
    } else if (errors.length) {
      failed += 1;
      console.error(`  lottie-web errors in ${job.input}:\n    ${errors.join('\n    ')}`);
    }
    if (fresh) {
      // The page may be stuck in a script: start over with a new one.
      await page.close().catch(() => {});
      page = await newPage();
    }
  }
  if (failed) {
    console.error(`${failed} job(s) had lottie-web errors`);
    process.exitCode = 1;
  }
} finally {
  await browser.close();
}
