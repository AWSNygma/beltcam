// Captures the geometry GORDIX Studio holds after importing a file, for beltcam-import's
// parity tests.
//
// Run:  cd ~/beltcam/tools/golden && node import.js [case-name ...]
//
// For each case it opens an original page in Google Chrome (network blocked), loads a fixture
// from fixtures/<app>/ through the file input the way the web test suite does, reads the
// page's globals and writes into crates/beltcam-import/tests/golden/<case>/:
//   input.<ext>           the fixture, so the Rust test is self-contained;
//   settings.json         page, fixture, the controls that were set (in the page's terms) and
//                         what the page showed after loading (e.g. its Total Width field);
//   reference-paths.json  the imported paths, with the coordinate frame they are in.
//
// Kinds of case:
//   dxf    GordixDXF.parse(text) from dxf-curves.js, the DXF reader all three pages share:
//          drawing units, Y up, with `closed` and `layer` per path (exact port target).
//   cnc    CNC.html `parts[].rawPath`: scaled to Total Width, centred, Y up, every path with
//          more than 2 points closed by repeating its first point. Smoothness set to its
//          minimum (0.01) so curves are sampled finely.
//   draw   draw.html `rawSvgPaths`: SVG user units through getCTM (Y down) or DXF units with Y
//          negated; never rescaled.
//   vc     vc.html `parts[].rawPath`: like cnc, but sorted by area. Smoothness 0.01.
//   raster draw.html `finalContours` after tracing a bitmap at the default settings (canvas
//          pixels, Y down, image spanning 0..width).
'use strict';
const fs = require('fs');
const os = require('os');
const path = require('path');
const { chromium } = require('playwright');

const SITE = process.env.GORDIX_STUDIO_DIR || path.join(os.homedir(), 'Documents', 'gordix-studio-offline');
const FIXTURES = path.join(__dirname, 'fixtures');
const OUT = path.join(__dirname, '..', '..', 'crates', 'beltcam-import', 'tests', 'golden');

const CASES = [
  // The DXF reader itself.
  { name: 'dxf-curves', kind: 'dxf', fixture: 'cnc/curves.dxf' },
  { name: 'dxf-shapes', kind: 'dxf', fixture: 'draw/shapes.dxf' },
  { name: 'dxf-shapes-inch', kind: 'dxf', fixture: 'draw/shapes-inch.dxf' },
  { name: 'dxf-entities', kind: 'dxf', fixture: 'vc/entities.dxf' },
  { name: 'dxf-bulge-holes', kind: 'dxf', fixture: 'cnc/shapes.dxf' },
  { name: 'dxf-blocks', kind: 'dxf', fixture: 'import/blocks.dxf' },
  { name: 'dxf-unitless', kind: 'dxf', fixture: 'import/unitless.dxf' },
  // How the pages size DXF drawings.
  { name: 'cnc-pocket-dxf', kind: 'cnc', fixture: 'cnc/pocket.dxf' },
  { name: 'draw-shapes-inch-dxf', kind: 'draw', fixture: 'draw/shapes-inch.dxf' },
  // SVG.
  { name: 'cnc-shapes-svg', kind: 'cnc', fixture: 'cnc/shapes.svg' },
  { name: 'cnc-margin-svg', kind: 'cnc', fixture: 'cnc/margin.svg' },
  { name: 'cnc-units-mm', kind: 'cnc', fixture: 'cnc/units-mm.svg' },
  { name: 'cnc-units-in', kind: 'cnc', fixture: 'cnc/units-in.svg' },
  { name: 'cnc-units-none', kind: 'cnc', fixture: 'cnc/units-none.svg' },
  { name: 'cnc-units-percent', kind: 'cnc', fixture: 'cnc/units-percent.svg' },
  { name: 'cnc-units-viewbox', kind: 'cnc', fixture: 'cnc/units-viewbox.svg' },
  { name: 'cnc-units-pt', kind: 'cnc', fixture: 'import/units-pt.svg' },
  { name: 'draw-shapes-svg', kind: 'draw', fixture: 'draw/shapes.svg' },
  { name: 'draw-small-on-page', kind: 'draw', fixture: 'draw/small-on-page.svg' },
  { name: 'draw-viewbox-only', kind: 'draw', fixture: 'draw/viewbox-only.svg' },
  { name: 'draw-features-svg', kind: 'draw', fixture: 'import/features.svg' },
  { name: 'vc-shapes-svg', kind: 'vc', fixture: 'vc/shapes.svg' },
  { name: 'vc-mm-svg', kind: 'vc', fixture: 'vc/mm.svg' },
  // Bitmap tracing (draw.html defaults: threshold 128, noise 10 px, smooth 3, segment 1 mm, width 100).
  { name: 'raster-square', kind: 'raster', fixture: 'draw/square.png' },
  { name: 'raster-square-transparent', kind: 'raster', fixture: 'draw/square-transparent.png' },
  { name: 'raster-ring', kind: 'raster', fixture: 'draw/ring.png' },
  { name: 'raster-circle', kind: 'raster', fixture: 'draw/circle.png' },
  { name: 'raster-speck', kind: 'raster', fixture: 'draw/speck.png' },
];

const PAGE = { dxf: 'CNC.html', cnc: 'CNC.html', draw: 'draw.html', vc: 'vc.html', raster: 'draw.html' };

async function newPage(browser) {
  const context = await browser.newContext({ acceptDownloads: false });
  await context.addInitScript(() => {
    localStorage.setItem('gordix-lang', 'en');
  });
  const page = await context.newPage();
  await page.route('**/*', (route) =>
    /^(file|data|blob):/.test(route.request().url()) ? route.continue() : route.abort('internetdisconnected'));
  const errors = [];
  page.on('pageerror', (e) => errors.push(e.message));
  return { context, page, errors };
}

// Sets a control the way a user does (value + input + change events).
async function setControl(page, sel, value) {
  await page.evaluate(([s, v]) => {
    const el = document.querySelector(s);
    el.value = String(v);
    el.dispatchEvent(new Event('input', { bubbles: true }));
    el.dispatchEvent(new Event('change', { bubbles: true }));
  }, [sel, value]);
}

async function settleDraw(page) {
  await page.waitForFunction(() => !/Processing|處理中|処理中/.test(document.getElementById('coord-range').innerText), null, { timeout: 10_000 });
  await page.waitForTimeout(300);
  await page.waitForFunction(() => document.getElementById('loading-spinner').classList.contains('hidden'));
}

const pts = (arr) => arr.map((q) => [q.x, q.y]);

async function capture(browser, c) {
  const { context, page, errors } = await newPage(browser);
  const file = path.join(FIXTURES, c.fixture);
  const settings = { page: PAGE[c.kind], fixture: c.fixture, kind: c.kind, controls: {}, after_load: {} };
  let ref;
  try {
    await page.goto('file://' + path.join(SITE, PAGE[c.kind]));
    await page.waitForLoadState('load');
    if (c.kind === 'dxf') {
      const text = fs.readFileSync(file, 'utf8');
      const r = await page.evaluate((t) => {
        const res = GordixDXF.parse(t);
        return { insunits: res.insunits, paths: res.paths.map((p) => ({ layer: p.layer, closed: p.closed, points: p.points.map((q) => [q.x, q.y]) })) };
      }, text);
      settings.call = 'GordixDXF.parse(text)';
      settings.after_load.insunits = r.insunits;
      ref = { source: 'GordixDXF.parse (dxf-curves.js)', frame: 'drawing units, Y up', paths: r.paths };
    } else if (c.kind === 'cnc') {
      await page.waitForFunction(() => document.querySelector('#three-container canvas'));
      await setControl(page, '#smooth-range', 0.01);
      settings.controls['#smooth-range'] = 0.01;
      settings.controls['#target-width'] = await page.inputValue('#target-width');
      await page.evaluate(() => { window.__prevRaw = rawFileData; });
      await page.setInputFiles('#file-input', file);
      await page.waitForFunction(() => rawFileData !== window.__prevRaw && !processing);
      settings.after_load['#target-width'] = await page.inputValue('#target-width');
      const paths = await page.evaluate(() => parts.map((p) => ({ layer: p.layer, points: p.rawPath.map((q) => [q.x, q.y]) })));
      ref = { source: 'CNC.html parts[].rawPath', frame: 'mm scaled to Total Width, centred, Y up, closed by repeating the first point', paths };
    } else if (c.kind === 'vc') {
      await page.waitForFunction(() => typeof scene !== 'undefined' && scene && typeof GordixLang !== 'undefined');
      await setControl(page, '#smooth-range', 0.01);
      settings.controls['#smooth-range'] = 0.01;
      await page.evaluate(() => { window.__prevParts = parts; });
      await page.setInputFiles('#file-input', file);
      await page.waitForFunction(() => parts !== window.__prevParts && parts.length > 0, null, { timeout: 10_000 });
      settings.after_load['#target-width'] = await page.inputValue('#target-width');
      const paths = await page.evaluate(() => parts.map((p) => ({ points: p.rawPath.map((q) => [q.x, q.y]) })));
      ref = { source: 'vc.html parts[].rawPath', frame: 'mm scaled to Total Width, centred, Y up, sorted by area, closed by repeating the first point', paths };
    } else if (c.kind === 'draw') {
      await page.setInputFiles('#file-input', file);
      await settleDraw(page);
      settings.after_load['#target-width'] = await page.inputValue('#target-width');
      settings.after_load['#coord-range'] = await page.locator('#coord-range').innerText();
      const paths = await page.evaluate(() => rawSvgPaths.map((p) => ({ points: p.map((q) => [q.x, q.y]) })));
      const frame = c.fixture.endsWith('.dxf') ? 'DXF units x $INSUNITS scale as draw.html reads it, Y negated' : 'SVG user units through getCTM(), Y down';
      ref = { source: 'draw.html rawSvgPaths', frame, paths };
    } else if (c.kind === 'raster') {
      await page.setInputFiles('#file-input', file);
      await settleDraw(page);
      settings.controls = { '#threshold-slider': 128, '#noise-slider': 10, '#smooth-iterations': 3, '#segment-length': 1.0, '#target-width': 100 };
      settings.after_load['#coord-range'] = await page.locator('#coord-range').innerText();
      const r = await page.evaluate(() => ({
        width: previewCanvas.width, height: previewCanvas.height,
        paths: finalContours.map((p) => ({ closed: !!p.closed, points: p.map((q) => [q.x, q.y]) })),
      }));
      settings.after_load.image = { width: r.width, height: r.height };
      ref = { source: 'draw.html finalContours', frame: 'canvas pixels, Y down, image spans 0..width', image: { width: r.width, height: r.height }, paths: r.paths };
    }
  } finally {
    await context.close();
  }
  if (errors.length) settings.page_errors = errors;
  return { settings, ref };
}

function writeCase(c, { settings, ref }) {
  const dir = path.join(OUT, c.name);
  fs.mkdirSync(dir, { recursive: true });
  fs.copyFileSync(path.join(FIXTURES, c.fixture), path.join(dir, 'input' + path.extname(c.fixture)));
  fs.writeFileSync(path.join(dir, 'settings.json'), JSON.stringify(settings, null, 2) + '\n');
  const head = JSON.stringify({ source: ref.source, frame: ref.frame, ...(ref.image ? { image: ref.image } : {}) }).slice(0, -1);
  const body = ref.paths.map((p) => JSON.stringify(p)).join(',\n');
  fs.writeFileSync(path.join(dir, 'reference-paths.json'), `${head},"paths":[\n${body}\n]}\n`);
}

(async () => {
  const only = process.argv.slice(2);
  const browser = await chromium.launch({ channel: 'chrome' });
  try {
    for (const c of CASES) {
      if (only.length && !only.includes(c.name)) continue;
      const result = await capture(browser, c);
      writeCase(c, result);
      console.log(`${c.name}: ${result.ref.paths.length} paths` + (result.settings.page_errors ? ` (page errors: ${result.settings.page_errors.join('; ')})` : ''));
    }
  } finally {
    await browser.close();
  }
})().catch((e) => { console.error(e); process.exit(1); });
