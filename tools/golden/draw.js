// Captures reference output from GORDIX Studio's Draw Converter (draw.html) for beltcam-draw's
// parity tests.
//
// Run:  cd ~/beltcam/tools/golden && node draw.js [case-name ...]
//
// For each case it opens the original page in Google Chrome, loads a fixture from
// fixtures/draw/, applies the settings through the UI the way the web test suite does
// (draw.spec.js), downloads the output, and writes into
// crates/beltcam-draw/tests/golden/<case>/:
//   settings.json         the settings used, in the page's own terms, plus the page's stats;
//   reference.gcode/.svg  the file the page downloaded;
//   reference-paths.json  (vector cases) the paths the page held after import (rawSvgPaths,
//                         page coordinates: mm, Y down) with a closed flag per path, so the
//                         Rust test can feed the generator the exact same geometry.
'use strict';
const fs = require('fs');
const os = require('os');
const path = require('path');
const { chromium } = require('playwright');

const SITE = process.env.GORDIX_STUDIO_DIR || path.join(os.homedir(), 'Documents', 'gordix-studio-offline');
const FIXTURES = path.join(__dirname, 'fixtures', 'draw');
const OUT = path.join(__dirname, '..', '..', 'crates', 'beltcam-draw', 'tests', 'golden');

// Settings use the page's control names. Anything not listed keeps the page default:
// threshold 128, noise 10 px, smooth 3, segment 1.0 mm, single-line off (width 12 px),
// fill off (angle 0, spacing 1.0), grayscale off (S 0..255), pen 0 (laser), width 100 (raster;
// vector files set it from the file), feed 1500, format gcode.
// `toggleAt` clicks (in canvas px) toggle the fill of the innermost contour under the point.
const CASES = [
  { name: 'square-default', file: 'square.png' },
  { name: 'square-transparent', file: 'square-transparent.png' },
  { name: 'gray-threshold-128', file: 'gray.png' },
  { name: 'gray-threshold-200', file: 'gray.png', threshold: 200 },
  { name: 'speck-noise-default', file: 'speck.png' },
  { name: 'speck-noise-0', file: 'speck.png', noise: 0 },
  { name: 'circle-smooth-0', file: 'circle.png', smooth: 0 },
  { name: 'circle-smooth-6-res-0.5', file: 'circle.png', smooth: 6, segment: 0.5 },
  { name: 'circle-res-5', file: 'circle.png', segment: 5 },
  { name: 'ring-fill-0', file: 'ring.png', fill: true },
  { name: 'ring-fill-45-spacing-2', file: 'ring.png', fill: true, angle: 45, spacing: 2 },
  { name: 'square-fill-90-spacing-0.5', file: 'square.png', fill: true, angle: 90, spacing: 0.5 },
  { name: 'circle-fill-135-spacing-1.5', file: 'circle.png', fill: true, angle: 135, spacing: 1.5 },
  { name: 'ring-fill-hole-toggled', file: 'ring.png', fill: true, toggleAt: [[100, 100]] },
  { name: 'gray-grayscale', file: 'gray.png', threshold: 200, fill: true, grayscale: true, maxS: 200, minS: 10 },
  { name: 'strokes-single-line', file: 'strokes.png', singleLine: true },
  { name: 'strokes-single-line-width-100', file: 'strokes.png', singleLine: true, singleLineWidth: 100 },
  { name: 'strokes-single-line-smooth-0', file: 'strokes.png', singleLine: true, smooth: 0 },
  { name: 'square-pen-10-width-200-feed-900', file: 'square.png', pen: 10, width: 200, feed: 900 },
  { name: 'svg-shapes', file: 'shapes.svg' },
  { name: 'svg-shapes-fill-45', file: 'shapes.svg', fill: true, angle: 45, spacing: 2 },
  { name: 'dxf-shapes', file: 'shapes.dxf' },
  { name: 'dxf-shapes-res-3', file: 'shapes.dxf', segment: 3 },
  { name: 'svg-export-square-fill', file: 'square.png', fill: true, format: 'svg' },
  { name: 'svg-export-gray-grayscale', file: 'gray.png', threshold: 200, fill: true, grayscale: true, maxS: 200, minS: 10, format: 'svg' },
];

// Wait for the 150 ms debounce + 50 ms processImage delay, then for the spinner to hide.
async function settle(page) {
  await page.waitForTimeout(300);
  await page.waitForFunction(() => document.getElementById('loading-spinner').classList.contains('hidden'));
  await page.evaluate(() => new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r))));
}

async function setValue(page, sel, v) {
  await page.locator(sel).fill(String(v));
  await settle(page);
}

async function runCase(browser, c) {
  const context = await browser.newContext({ acceptDownloads: true });
  const page = await context.newPage();
  await page.route('**/*', (route) => (/^(file|data|blob):/.test(route.request().url()) ? route.continue() : route.abort()));
  await page.addInitScript(() => localStorage.setItem('gordix-lang', 'en'));
  await page.goto('file://' + path.join(SITE, 'draw.html'));
  await page.waitForLoadState('load');

  await page.setInputFiles('#file-input', path.join(FIXTURES, c.file));
  await page.waitForFunction(() => !/Processing/.test(document.getElementById('coord-range').innerText), null, { timeout: 10000 });
  await settle(page);

  if (c.threshold !== undefined) await setValue(page, '#threshold-slider', c.threshold);
  if (c.noise !== undefined) await setValue(page, '#noise-slider', c.noise);
  if (c.smooth !== undefined) await setValue(page, '#smooth-iterations', c.smooth);
  if (c.segment !== undefined) await setValue(page, '#segment-length', c.segment);
  if (c.pen !== undefined) await setValue(page, '#pen-diameter', c.pen);
  if (c.width !== undefined) await setValue(page, '#target-width', c.width);
  if (c.feed !== undefined) await setValue(page, '#feed-rate', c.feed);
  if (c.singleLine) {
    await page.locator('#single-line-mode').check();
    await settle(page);
    if (c.singleLineWidth !== undefined) {
      await page.locator('#single-line-width').fill(String(c.singleLineWidth));
      await page.locator('#single-line-width').blur();
      await settle(page);
    }
  }
  if (c.fill) {
    await page.locator('#enable-fill').check();
    await settle(page);
    // Make sure every shape starts selected (the page keeps stale indices otherwise).
    await page.click('#btn-select-all-fill');
    await settle(page);
    if (c.angle !== undefined) {
      await page.selectOption('#fill-angle', String(c.angle));
      await settle(page);
    }
    if (c.spacing !== undefined) await setValue(page, '#fill-spacing', c.spacing);
    if (c.grayscale) {
      await page.locator('#enable-grayscale-fill').check();
      await settle(page);
      if (c.maxS !== undefined) await setValue(page, '#max-s-power', c.maxS);
      if (c.minS !== undefined) await setValue(page, '#min-s-power', c.minS);
    }
    for (const [x, y] of c.toggleAt || []) {
      // Same effect as clicking the shape in the preview: toggle the innermost contour there.
      await page.evaluate(([x, y]) => {
        const inside = (p) => {
          let r = false;
          for (let i = 0, j = p.length - 1; i < p.length; j = i++) {
            const a = p[i], b = p[j];
            if ((a.y > y) !== (b.y > y) && x < ((b.x - a.x) * (y - a.y)) / (b.y - a.y) + a.x) r = !r;
          }
          return r;
        };
        const area = (p) => Math.abs(p.reduce((s, a, i) => { const b = p[(i + 1) % p.length]; return s + a.x * b.y - b.x * a.y; }, 0) / 2);
        let best = -1;
        finalContours.forEach((p, i) => { if (inside(p) && (best < 0 || area(p) < area(finalContours[best]))) best = i; });
        if (best >= 0) {
          if (selectedContourIndices.has(best)) selectedContourIndices.delete(best); else selectedContourIndices.add(best);
          recomputeFillLines();
        }
      }, [x, y]);
      await settle(page);
    }
  }
  const format = c.format || 'gcode';
  if (format === 'svg') {
    await page.click('#format-svg');
    await settle(page);
  }

  const settings = await page.evaluate(() => ({
    threshold: +document.getElementById('threshold-slider').value,
    noise: +document.getElementById('noise-slider').value,
    smooth: +document.getElementById('smooth-iterations').value,
    segment: +document.getElementById('segment-length').value,
    singleLine: document.getElementById('single-line-mode').checked,
    singleLineWidth: +document.getElementById('single-line-width').value,
    fill: document.getElementById('enable-fill').checked,
    angle: +document.getElementById('fill-angle').value,
    spacing: +document.getElementById('fill-spacing').value,
    grayscale: document.getElementById('enable-grayscale-fill').checked,
    minS: +document.getElementById('min-s-power').value,
    maxS: +document.getElementById('max-s-power').value,
    pen: +document.getElementById('pen-diameter').value,
    width: +document.getElementById('target-width').value,
    feed: +document.getElementById('feed-rate').value,
    canvas: [previewCanvas.width, previewCanvas.height],
    stats: document.getElementById('coord-range').innerText,
    contours: finalContours.length,
    fillLines: finalFillLines.length,
    selected: [...selectedContourIndices].sort((a, b) => a - b),
  }));
  Object.assign(settings, { file: c.file, format, toggleAt: c.toggleAt || [] });

  const [dl] = await Promise.all([page.waitForEvent('download'), page.click('#download-btn')]);
  const dir = path.join(OUT, c.name);
  fs.mkdirSync(dir, { recursive: true });
  const refName = format === 'svg' ? 'reference.svg' : 'reference.gcode';
  await dl.saveAs(path.join(dir, refName));
  settings.downloadName = dl.suggestedFilename();

  const isVector = /\.(svg|dxf)$/i.test(c.file);
  if (isVector) {
    const text = fs.readFileSync(path.join(FIXTURES, c.file), 'utf8');
    const paths = await page.evaluate(([text, isDxf]) => {
      const raw = rawSvgPaths;
      let closed;
      if (isDxf) {
        // draw.html keeps only .points; the closed flag comes from the same parser.
        const parsed = GordixDXF.parse(text).paths.filter((p) => p.points.length > 1);
        closed = parsed.map((p) => !!p.closed);
      } else {
        // SVG sampling loses the flag; a sampled path that ends where it starts is closed.
        closed = raw.map((pts) => Math.hypot(pts[0].x - pts[pts.length - 1].x, pts[0].y - pts[pts.length - 1].y) < 1e-3);
      }
      return raw.map((pts, i) => ({ closed: closed[i], points: pts.map((p) => [p.x, p.y]) }));
    }, [text, /\.dxf$/i.test(c.file)]);
    fs.writeFileSync(path.join(dir, 'reference-paths.json'), JSON.stringify({ units: 'mm, page coordinates (Y down)', paths }) + '\n');
  }
  fs.writeFileSync(path.join(dir, 'settings.json'), JSON.stringify(settings, null, 2) + '\n');
  await context.close();
  console.log(`${c.name}: ${settings.contours} contours, ${settings.fillLines} fill lines -> ${refName}`);
}

(async () => {
  const only = process.argv.slice(2);
  const browser = await chromium.launch({ channel: 'chrome' });
  try {
    for (const c of CASES) {
      if (only.length && !only.includes(c.name)) continue;
      await runCase(browser, c);
    }
  } finally {
    await browser.close();
  }
})().catch((e) => {
  console.error(e);
  process.exit(1);
});
