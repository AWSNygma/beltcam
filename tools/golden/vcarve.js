#!/usr/bin/env node
// Captures reference output from GORDIX Studio's V-Carve & Grayscale Relief page (vc.html) for the
// beltcam-vcarve parity tests.
//
// Run:   cd tools/golden && node vcarve.js            (all cases)
//        node vcarve.js vc-slot-v90 relief-grad-45     (only these cases)
// Env:   GORDIX_STUDIO_DIR  folder with the original pages (default ~/Documents/gordix-studio-offline)
//
// For each case it writes crates/beltcam-vcarve/tests/golden/<case>/:
//   settings.json         what was set in the page, the page's resulting jobConfig, the estimated
//                         time it showed, and the message box text when it refused to carve;
//   reference.gcode       the file the page downloaded (absent when it refused);
//   reference-paths.json  the geometry the page carved from (part outlines after import, scaled by
//                         the group scale, in the page's part order), or for relief the image area
//                         and a sample of the grey values the page read from its canvas.
//
// The page's DXF import is broken (TEST_REPORT.md), so inputs are SVG and bitmaps only.
'use strict';
const fs = require('fs');
const os = require('os');
const path = require('path');
const { chromium } = require('playwright');

const SITE = process.env.GORDIX_STUDIO_DIR || path.join(os.homedir(), 'Documents', 'gordix-studio-offline');
const FIXTURES = path.join(__dirname, 'fixtures', 'vc');
const OUT = path.resolve(__dirname, '..', '..', 'crates', 'beltcam-vcarve', 'tests', 'golden');

// mode: 'vcarve' | 'line' | 'relief'. Fields are the page's own input ids/values.
// targetWidth: the "Total Width" box (for SVG it is set after loading and the file is reprocessed).
const CASES = [
  // ---- V-carve, medial axis (VC 2.0) ----
  { name: 'vc-slot-v90', file: 'slot.svg', mode: 'vcarve', targetWidth: 100, note: 'defaults: 6 mm 90 deg V-bit, depth 3' },
  { name: 'vc-slot-v120', file: 'slot.svg', mode: 'vcarve', targetWidth: 100, fields: { 'vbit-angle': 120 }, note: 'depth 3 is clamped to the bit max 1.73' },
  { name: 'vc-slot-v60-d5', file: 'slot.svg', mode: 'vcarve', targetWidth: 100, fields: { 'vbit-angle': 60, 'mill-depth': 5 } },
  { name: 'vc-slot-ball6', file: 'slot.svg', mode: 'vcarve', targetWidth: 100, tool: 'ballnose', fields: { 'mill-depth': 3 } },
  { name: 'vc-slot-res01-f800', file: 'slot.svg', mode: 'vcarve', targetWidth: 100, fields: { resolution: 0.1, 'job-f': 800 } },
  { name: 'vc-slot-res05', file: 'slot.svg', mode: 'vcarve', targetWidth: 100, fields: { resolution: 0.5 } },
  { name: 'vc-slot-scale05', file: 'slot.svg', mode: 'vcarve', targetWidth: 100, resizeW: 50, note: 'group resized to 50 mm: slot becomes 30 x 2' },
  { name: 'vc-square5-odd', file: 'square.svg', mode: 'vcarve', targetWidth: 5, layer: 'odd', note: 'inverted: carve the 5 mm square itself' },
  { name: 'vc-shapes', file: 'shapes.svg', mode: 'vcarve', note: 'auto width 295.27; only the nested 5.3 mm square is carved' },
  { name: 'vc-ring-odd', file: 'ring.png', mode: 'vcarve', targetWidth: 100, layer: 'odd', note: 'inverted ring traced from a bitmap' },
  { name: 'vc-ring-odd-ball6', file: 'ring.png', mode: 'vcarve', targetWidth: 100, layer: 'odd', tool: 'ballnose', fields: { 'mill-depth': 3 } },
  { name: 'vc-wide-circle-error', file: 'wide-circle.svg', mode: 'vcarve', targetWidth: 100, note: '40 mm hole: too wide for the bit' },
  { name: 'vc-slot-odd-error', file: 'slot.svg', mode: 'vcarve', targetWidth: 100, layer: 'odd', note: 'inverted: the 100 mm frame is too wide' },
  // ---- Line V-carve ----
  { name: 'line-square-f1000', file: 'square.svg', mode: 'line', targetWidth: 100 },
  { name: 'line-square-f100', file: 'square.svg', mode: 'line', targetWidth: 100, fields: { 'job-f': 100 } },
  { name: 'line-slot-d15-res05', file: 'slot.svg', mode: 'line', targetWidth: 100, fields: { 'mill-depth': 1.5, resolution: 0.5 } },
  // ---- Grayscale relief ----
  { name: 'relief-grad-intaglio', file: 'gradient.png', mode: 'relief', targetWidth: 40 },
  { name: 'relief-grad-emboss', file: 'gradient.png', mode: 'relief', targetWidth: 40, layer: 'odd' },
  { name: 'relief-grad-90', file: 'gradient.png', mode: 'relief', targetWidth: 40, fields: { 'path-angle-select': '90' } },
  { name: 'relief-grad-45', file: 'gradient.png', mode: 'relief', targetWidth: 40, fields: { 'path-angle-select': '45' } },
  { name: 'relief-grad-stepover05', file: 'gradient.png', mode: 'relief', targetWidth: 40, fields: { 'path-overlap': 0.5, resolution: 0.5 } },
  { name: 'relief-grad-stepover-reset', file: 'gradient.png', mode: 'relief', targetWidth: 40, fields: { 'mill-d': 1, resolution: 1 }, note: '1 mm tool: stepover 1.8 > 0.9 is reset to 0.3' },
  { name: 'relief-ring-ball6', file: 'ring.png', mode: 'relief', targetWidth: 60, tool: 'ballnose', fields: { resolution: 0.4 } },
  { name: 'relief-ring-vbit', file: 'ring.png', mode: 'relief', targetWidth: 60, fields: { resolution: 0.4 } },
];

async function openPage(browser) {
  const ctx = await browser.newContext({ acceptDownloads: true, viewport: { width: 1400, height: 900 } });
  const page = await ctx.newPage();
  await page.addInitScript(() => localStorage.setItem('gordix-lang', 'en'));
  await page.route('**/*', (route) => (/^(file|data|blob):/.test(route.request().url()) ? route.continue() : route.abort()));
  const errors = [];
  page.on('pageerror', (e) => errors.push(String(e)));
  await page.goto('file://' + path.join(SITE, 'vc.html'));
  await page.waitForFunction(() => typeof scene !== 'undefined' && scene && typeof GordixLang !== 'undefined');
  return { ctx, page, errors };
}

async function setField(page, id, value) {
  const el = page.locator('#' + id);
  const tag = await el.evaluate((e) => e.tagName);
  if (tag === 'SELECT') await page.selectOption('#' + id, String(value));
  else {
    await page.fill('#' + id, String(value));
    await el.dispatchEvent('input');
  }
}

async function runCase(browser, c) {
  const { ctx, page, errors } = await openPage(browser);
  const isImg = /\.(png|jpe?g|webp|bmp)$/i.test(c.file);
  if (isImg && c.targetWidth) await page.fill('#target-width', String(c.targetWidth));
  await page.setInputFiles('#file-input', path.join(FIXTURES, c.file));
  await page.waitForFunction(() => parts.length > 0, null, { timeout: 15000 });
  if (!isImg && c.targetWidth) {
    await page.fill('#target-width', String(c.targetWidth));
    await page.click('#process-img-btn');
    await page.waitForFunction((w) => {
      let a = Infinity, b = -Infinity;
      parts.forEach((p) => p.rawPath.forEach((q) => { a = Math.min(a, q.x); b = Math.max(b, q.x); }));
      return Math.abs(b - a - w) < 1e-6;
    }, c.targetWidth);
  }
  if (c.mode === 'relief') {
    await page.check('#relief-25d-check');
    // the reprocess is async: wait for the single image-sized rectangle and the job panel values
    await page.waitForFunction(() => parts.length === 1 && parts[0].rawPath.length === 5 && selectedIndices.size === 1
      && document.getElementById('resize-w').value !== '');
  } else {
    await page.click('#select-all');
    if (c.mode === 'line') await page.check('#line-vcarve-check');
  }
  // Order matters: changing the tool type or the layer reloads every field from the part's last
  // jobConfig (a page bug), so set those first and the typed fields after.
  if (c.tool) await page.selectOption('#tool-type-select', c.tool);
  if (c.layer) await page.selectOption('#vcarve-layer-select', c.layer);
  for (const [id, v] of Object.entries(c.fields || {})) await setField(page, id, v);
  if (c.resizeW) await setField(page, 'resize-w', c.resizeW);

  // groupScale exactly as the Apply handler computes it (before Apply rewrites anything)
  const groupScale = await page.evaluate(() => {
    let minX = Infinity, maxX = -Infinity;
    selectedIndices.forEach((idx) => parts[idx].rawPath.forEach((pt) => { minX = Math.min(minX, pt.x); maxX = Math.max(maxX, pt.x); }));
    return parseFloat(document.getElementById('resize-w').value) / (maxX - minX);
  });
  await page.click('#apply-job-btn');
  await page.waitForTimeout(200);

  const state = await page.evaluate(() => {
    const modal = document.getElementById('message-modal');
    const first = Array.from(selectedIndices)[0];
    return {
      modal: modal.classList.contains('hidden') ? null : document.getElementById('modal-message-text').innerText,
      estTime: document.getElementById('est-time').innerText,
      depthHint: document.getElementById('depth-limit-hint').innerText,
      stepoverHint: document.getElementById('stepover-limit-hint').innerText,
      jobConfig: parts[first].jobConfig,
      smoothness: parseFloat(document.getElementById('smooth-range').value),
      threshold: parseFloat(document.getElementById('threshold').value),
      targetWidth: parseFloat(document.getElementById('target-width').value),
      resizeW: parseFloat(document.getElementById('resize-w').value),
      parts: parts.map((p) => ({ id: p.id, n: p.rawPath.length, method: p.appliedMethod, toolpaths: p.toolpath ? p.toolpath.length : 0 })),
    };
  });

  const ref = await page.evaluate(({ gs, relief }) => {
    const out = { groupScale: gs, paths: parts.map((p) => p.rawPath.map((q) => [q.x * gs, q.y * gs])) };
    if (relief && loadedImageCanvas) {
      let minX = Infinity, maxX = -Infinity, minY = Infinity, maxY = -Infinity;
      parts[0].rawPath.forEach((pt) => { minX = Math.min(minX, pt.x); maxX = Math.max(maxX, pt.x); minY = Math.min(minY, pt.y); maxY = Math.max(maxY, pt.y); });
      const w = loadedImageCanvas.width, h = loadedImageCanvas.height;
      const data = loadedImageCanvas.getContext('2d').getImageData(0, 0, w, h).data;
      const samples = [];
      for (let k = 0; k < 64; k++) {
        const x = (k * 37) % w, y = (k * 53) % h;
        const i = (y * w + x) * 4;
        samples.push([x, y, 0.299 * data[i] + 0.587 * data[i + 1] + 0.114 * data[i + 2]]);
      }
      samples.push([w - 1, h - 1, 0.299 * data[(h * w - 1) * 4] + 0.587 * data[(h * w - 1) * 4 + 1] + 0.114 * data[(h * w - 1) * 4 + 2]]);
      out.relief = { mmW: (maxX - minX) * gs, mmH: (maxY - minY) * gs, imgW: w, imgH: h, samples };
    }
    return out;
  }, { gs: groupScale, relief: c.mode === 'relief' });

  const dir = path.join(OUT, c.name);
  fs.rmSync(dir, { recursive: true, force: true });
  fs.mkdirSync(dir, { recursive: true });
  let gcode = null;
  if (!state.modal) {
    const [dl] = await Promise.all([page.waitForEvent('download', { timeout: 30000 }), page.click('#export-gcode')]);
    const tmp = path.join(dir, 'reference.gcode');
    await dl.saveAs(tmp);
    gcode = fs.readFileSync(tmp, 'utf8');
  }
  const settings = {
    case: c.name,
    note: c.note || '',
    file: c.file,
    mode: c.mode,
    set: { tool: c.tool || null, layer: c.layer || null, fields: c.fields || {}, resizeW: c.resizeW || null, targetWidth: c.targetWidth || null },
    page: state,
    groupScale,
    captured: { by: 'tools/golden/vcarve.js', page: 'vc.html', chrome: browser.version() },
  };
  fs.writeFileSync(path.join(dir, 'settings.json'), JSON.stringify(settings, null, 1) + '\n');
  fs.writeFileSync(path.join(dir, 'reference-paths.json'), JSON.stringify(ref) + '\n');
  await ctx.close();
  if (errors.length) throw new Error(`${c.name}: page errors: ${errors.join('; ')}`);
  return { lines: gcode ? gcode.split('\n').length : 0, modal: state.modal, est: state.estTime };
}

(async () => {
  const only = process.argv.slice(2);
  const cases = only.length ? CASES.filter((c) => only.includes(c.name)) : CASES;
  if (!cases.length) throw new Error('no such case: ' + only.join(', '));
  const browser = await chromium.launch({ channel: 'chrome', headless: true });
  try {
    for (const c of cases) {
      const r = await runCase(browser, c);
      console.log(`${c.name.padEnd(28)} ${r.modal ? 'refused: ' + r.modal.slice(0, 50) : r.lines + ' lines, est ' + r.est}`);
    }
  } finally {
    await browser.close();
  }
})().catch((e) => {
  console.error(e);
  process.exit(1);
});
