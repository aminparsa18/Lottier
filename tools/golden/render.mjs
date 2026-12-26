// Renders lottie-web reference images (planning.md D21), called by `cargo xtask golden --update`.
//
// Usage: node render.mjs <jobs.json>
// jobs.json: [{ "input": "<file.json>", "frame": 0, "width": 100, "height": 100,
//               "output": "<file.png>" }, ...]
//
// Each job loads the animation with lottie-web's SVG renderer (the reference, not the canvas
// renderer) into a width x height container, stops at `frame` and screenshots the container
// with a transparent background (straight-alpha PNG). Chromium runs headless with an sRGB
// colour profile, so colours are not managed for the display.

import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { chromium } from 'playwright';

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
try {
  const page = await browser.newPage({ deviceScaleFactor: 1, viewport: { width: 64, height: 64 } });
  await page.setContent(
    '<!doctype html><html><head><style>html,body{margin:0;padding:0;background:transparent}' +
      '#c{overflow:hidden}</style></head><body><div id="c"></div></body></html>',
  );
  await page.addScriptTag({ content: lottieJs });
  // lottie-web errors (an exception while building or drawing) would leave a blank or partial
  // reference: report them with the job, and fail at the end.
  let errors = [];
  page.on('pageerror', (e) => errors.push(String(e)));
  page.on('console', (m) => {
    if (m.type() === 'error') errors.push(m.text());
  });
  let failed = 0;

  for (const job of jobs) {
    const data = JSON.parse(fs.readFileSync(job.input, 'utf8'));
    await page.setViewportSize({ width: job.width, height: job.height });
    await page.evaluate(
      ({ data, width, height, frame }) =>
        new Promise((resolve, reject) => {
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
          const show = () => {
            anim.goToAndStop(frame, true);
            // Two animation frames: the SVG has been laid out and painted.
            requestAnimationFrame(() => requestAnimationFrame(resolve));
          };
          anim.addEventListener('data_failed', () => reject(new Error('data_failed')));
          if (anim.isLoaded) show();
          else anim.addEventListener('DOMLoaded', show);
        }),
      { data, width: job.width, height: job.height, frame: job.frame },
    );
    fs.mkdirSync(path.dirname(job.output), { recursive: true });
    await page.locator('#c').screenshot({ path: job.output, omitBackground: true });
    console.log(`${job.output}`);
    if (errors.length) {
      failed += 1;
      console.error(`  lottie-web errors in ${job.input}:\n    ${errors.join('\n    ')}`);
      errors = [];
    }
  }
  if (failed) {
    console.error(`${failed} job(s) had lottie-web errors`);
    process.exitCode = 1;
  }
} finally {
  await browser.close();
}
