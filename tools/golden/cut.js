// Captures reference output from GORDIX Studio's Cut Converter (CNC.html) for beltcam-cut's
// parity tests.
//
// Run: cd tools/golden && node cut.js            (all cases)
//      node cut.js laser-rect pocket-island-ccw  (only these)
//
// For every case it opens the original page in Google Chrome (network blocked), loads a DXF
// from fixtures/cnc/, applies the job settings through the page's own form exactly as the
// web test suite does (tests/cnc.spec.js), clicks "Download file" and writes to
// crates/beltcam-cut/tests/golden/<case>/:
//   settings.json         - the inputs in the page's terms (file, Total Width, per-step selection
//                           and job form values)
//   reference.gcode       - the G-code the page downloaded
//   reference-paths.json  - the parts the page held after import (centred mm coordinates,
//                           nesting depth, layer, whether the DXF entity was closed) and the
//                           page's displayed time estimate
//
// Original page: ~/Documents/gordix-studio-offline/CNC.html (MIT, (c) GORDIX || cubiio).
const fs = require('fs');
const os = require('os');
const path = require('path');
const { chromium } = require('playwright');

const SITE = process.env.GORDIX_STUDIO_DIR || path.join(os.homedir(), 'Documents', 'gordix-studio-offline');
const FIX = path.join(__dirname, 'fixtures', 'cnc');
const OUT = path.join(__dirname, '..', '..', 'crates', 'beltcam-cut', 'tests', 'golden');

// ------------------------------------------------------------------ extra fixtures
// Small DXF files for cases the web test suite's fixtures do not cover. Written here so they
// can be regenerated; same DXF dialect as fixtures/cnc/make-fixtures.js.
const dxfDoc = (entities) =>
  ['0', 'SECTION', '2', 'HEADER', '9', '$INSUNITS', '70', '4', '0', 'ENDSEC',
    '0', 'SECTION', '2', 'ENTITIES', entities, '0', 'ENDSEC', '0', 'EOF', ''].join('\n');
const lw = (layer, verts, closed = true) => {
  const out = ['0', 'LWPOLYLINE', '8', layer, '90', String(verts.length), '70', closed ? '1' : '0'];
  verts.forEach(([x, y, b]) => {
    out.push('10', String(x), '20', String(y));
    if (b) out.push('42', String(b));
  });
  return out.join('\n');
};
const circle = (layer, cx, cy, r) => ['0', 'CIRCLE', '8', layer, '10', String(cx), '20', String(cy), '40', String(r)].join('\n');
const line = (layer, x1, y1, x2, y2) =>
  ['0', 'LINE', '8', layer, '10', String(x1), '20', String(y1), '11', String(x2), '21', String(y2)].join('\n');
const sq = (x0, y0, x1, y1) => [[x0, y0], [x1, y0], [x1, y1], [x0, y1]];

const EXTRA = {
  // Plate with a square hole that holds a loose square (depth 0/1/2), a round hole, and a
  // second separate plate: exercises nesting depth, inner -> outer and deepest-first order.
  'cut-nested.dxf': dxfDoc([
    lw('Plate', sq(0, 0, 100, 60)),
    lw('Holes', sq(10, 10, 50, 50)),
    lw('Parts', sq(20, 20, 40, 40)),
    circle('Holes', 75, 30, 8),
    lw('Plate', sq(120, 10, 150, 40)),
  ].join('\n')),
  // A closed frame, an open zig-zag polyline and a single LINE inside it.
  'cut-open.dxf': dxfDoc([
    lw('Frame', sq(0, 0, 60, 40)),
    lw('Open', [[10, 10], [25, 30], [40, 10], [50, 30]], false),
    line('Open', 5, 35, 55, 35),
  ].join('\n')),
  // Plate with a d10 and a d8 hole: inner tabs get reduced (d10) and do not fit (d8).
  'cut-small-holes.dxf': dxfDoc([
    lw('Plate', sq(0, 0, 60, 30)),
    circle('Holes', 15, 15, 5),
    circle('Holes', 45, 15, 4),
  ].join('\n')),
  // 80 x 50 plate with r5 rounded corners (bulge 0.4142 = 90 deg arc) and a large disc.
  'cut-rounded.dxf': dxfDoc([
    lw('Plate', [[5, 0, 0], [75, 0, 0.41421356], [80, 5, 0], [80, 45, 0.41421356], [75, 50, 0],
      [5, 50, 0.41421356], [0, 45, 0], [0, 5, 0.41421356]]),
    circle('Disc', 130, 25, 25),
  ].join('\n')),
};

function writeExtraFixtures() {
  for (const [name, text] of Object.entries(EXTRA)) fs.writeFileSync(path.join(FIX, name), text);
}

// ------------------------------------------------------------------ cases
// steps: each selects parts (by index in the page's part list, or 'all') and applies a job.
// Job keys mirror the page's form: type, res, f, d, depth, step, overlap, tabs {w, h}.
const CASES = [
  { name: 'laser-rect', file: 'rect.dxf', width: 100, steps: [{ select: 'all', job: { type: 'laser', f: 1000 } }] },
  { name: 'laser-shapes', file: 'shapes.dxf', width: 100, steps: [{ select: 'all', job: { type: 'laser', f: 800 } }] },
  { name: 'outer-rect', file: 'rect.dxf', width: 100, steps: [{ select: 'all', job: { type: 'outer', d: 6.35, depth: 3, step: 1, f: 1000 } }] },
  { name: 'outer-uneven-passes', file: 'rect.dxf', width: 80, steps: [{ select: 'all', job: { type: 'outer', d: 4, depth: 2.5, step: 1, f: 900 } }] },
  {
    name: 'shapes-inner-outer', file: 'shapes.dxf', width: 100,
    steps: [{ select: [1, 2], job: { type: 'inner' } }, { select: [0], job: { type: 'outer' } }],
  },
  {
    name: 'shapes-laser-inner-outer', file: 'shapes.dxf', width: 100,
    steps: [{ select: [0], job: { type: 'outer' } }, { select: [1], job: { type: 'inner' } }, { select: [2], job: { type: 'laser' } }],
  },
  {
    name: 'shapes-group-settings', file: 'shapes.dxf', width: 100,
    steps: [
      { select: [0], job: { type: 'outer', f: 1500, d: 3.175, depth: 4, step: 2 } },
      { select: [1], job: { type: 'inner', f: 800, d: 6.35, depth: 3, step: 1.5 } },
      { select: [2], job: { type: 'pocket', f: 600, d: 3, depth: 1, step: 1, overlap: 0.4 } },
    ],
  },
  { name: 'pocket-rect', file: 'pocket.dxf', width: 40, steps: [{ select: 'all', job: { type: 'pocket', d: 6, depth: 2, step: 1, overlap: 0.5 } }] },
  { name: 'pocket-rect-overlap', file: 'pocket.dxf', width: 40, steps: [{ select: 'all', job: { type: 'pocket', d: 6, depth: 1, step: 1, overlap: 0.25 } }] },
  { name: 'pocket-island-cw', file: 'island-cw.dxf', width: 60, steps: [{ select: 'all', job: { type: 'pocket', d: 6, depth: 1, step: 1 } }] },
  { name: 'pocket-island-ccw', file: 'island-ccw.dxf', width: 60, steps: [{ select: 'all', job: { type: 'pocket', d: 6, depth: 1, step: 1 } }] },
  { name: 'pocket-shapes', file: 'shapes.dxf', width: 100, steps: [{ select: 'all', job: { type: 'pocket', d: 6.35, depth: 1, step: 1 } }] },
  { name: 'tabs-rect', file: 'rect.dxf', width: 100, steps: [{ select: 'all', job: { type: 'outer', depth: 6, step: 2, tabs: { w: 5, h: 2 } } }] },
  { name: 'tabs-wide-clamped', file: 'rect.dxf', width: 100, steps: [{ select: 'all', job: { type: 'outer', depth: 6, step: 2, tabs: { w: 20, h: 2 } } }] },
  { name: 'tabs-short-rect', file: 'rect.dxf', width: 50, steps: [{ select: 'all', job: { type: 'outer', depth: 3, step: 1, tabs: { w: 5, h: 1.5 } } }] },
  { name: 'tabs-long-rect', file: 'rect.dxf', width: 300, steps: [{ select: 'all', job: { type: 'outer', depth: 4, step: 2, tabs: { w: 6, h: 3 } } }] },
  { name: 'tabs-high', file: 'rect.dxf', width: 100, steps: [{ select: 'all', job: { type: 'outer', depth: 3, step: 1.5, tabs: { w: 4, h: 6 } } }] },
  {
    name: 'tabs-small-holes', file: 'cut-small-holes.dxf', width: 60,
    steps: [{ select: [1, 2], job: { type: 'inner', d: 3.175, depth: 3, step: 1, tabs: { w: 5, h: 2 } } }, { select: [0], job: { type: 'outer', d: 3.175, depth: 3, step: 1, tabs: { w: 5, h: 2 } } }],
  },
  { name: 'tabs-rounded', file: 'cut-rounded.dxf', width: 155, steps: [{ select: 'all', job: { type: 'outer', depth: 3, step: 1, tabs: { w: 5, h: 2 } } }] },
  { name: 'nested-outer', file: 'cut-nested.dxf', width: 150, steps: [{ select: 'all', job: { type: 'outer', d: 3.175, depth: 2, step: 1 } }] },
  {
    name: 'nested-mixed', file: 'cut-nested.dxf', width: 150,
    steps: [{ select: [1, 3], job: { type: 'inner', d: 3.175, depth: 2, step: 1 } }, { select: [0, 2, 4], job: { type: 'outer', d: 3.175, depth: 2, step: 1 } }],
  },
  { name: 'open-laser', file: 'cut-open.dxf', width: 60, steps: [{ select: 'all', job: { type: 'laser', f: 1000 } }] },
  { name: 'open-outer', file: 'cut-open.dxf', width: 60, steps: [{ select: 'all', job: { type: 'outer', d: 3.175, depth: 1, step: 1 } }] },
  { name: 'vertical-line-laser', file: 'vertical-line.dxf', width: 100, steps: [{ select: 'all', job: { type: 'laser' } }] },
  { name: 'resolution-coarse', file: 'shapes.dxf', width: 100, steps: [{ select: [1], job: { type: 'inner', res: 5, depth: 1, step: 1 } }] },
];

// ------------------------------------------------------------------ page driving
async function openPage(browser) {
  const page = await browser.newPage();
  await page.route('**/*', (route) => (/^(file|data|blob):/.test(route.request().url()) ? route.continue() : route.abort()));
  await page.goto('file://' + path.join(SITE, 'CNC.html'));
  await page.waitForLoadState('load');
  await page.locator('#three-container canvas').waitFor();
  return page;
}

async function load(page, file, width) {
  await page.fill('#target-width', String(width));
  await page.evaluate(() => { window.__prevRaw = rawFileData; });
  await page.setInputFiles('#file-input', path.join(FIX, file));
  await page.waitForFunction(() => rawFileData !== window.__prevRaw && !processing);
}

const cards = (page) => page.locator('#part-list .toggle-vis').locator('xpath=../..');

// Selects exactly the given part indices by clicking cards, as a user would.
async function select(page, which) {
  const n = await page.evaluate(() => parts.length);
  const want = which === 'all' ? [...Array(n).keys()] : which;
  const current = await page.evaluate(() => [...selectedIndices]);
  for (const i of current) if (!want.includes(i)) await cards(page).nth(i).locator('span').first().click();
  for (const i of want) {
    const sel = await page.evaluate(() => [...selectedIndices]);
    if (!sel.includes(i)) await cards(page).nth(i).locator('span').first().click();
  }
}

// Same as applyJob() in tests/cnc.spec.js.
async function applyJob(page, o) {
  if (o.type) await page.selectOption('#job-type', o.type);
  const fields = { res: '#resolution', f: '#job-f', d: '#mill-d', depth: '#mill-depth', step: '#mill-step', overlap: '#mill-overlap' };
  for (const [k, sel] of Object.entries(fields)) if (o[k] !== undefined) await page.fill(sel, String(o[k]));
  if (o.tabs) {
    await page.check('#job-use-tab');
    if (o.tabs.w !== undefined) await page.fill('#tab-w', String(o.tabs.w));
    if (o.tabs.h !== undefined) await page.fill('#tab-h', String(o.tabs.h));
  } else if (await page.locator('#job-use-tab').isVisible()) {
    await page.uncheck('#job-use-tab');
  }
  await page.click('#apply-job-btn');
}

async function runCase(browser, c) {
  const page = await openPage(browser);
  page.on('dialog', (d) => d.accept()); // tab-warning confirm() before export
  await load(page, c.file, c.width);
  await page.selectOption('#group-by', 'none');
  for (const s of c.steps) {
    await select(page, s.select);
    await applyJob(page, s.job);
  }
  const est = await page.locator('#est-time').innerText();
  const tabWarnings = await page.evaluate(() => {
    const saved = currentLang;
    currentLang = 'en';
    const out = [];
    parts.forEach((p) => { if (p.visible && p.toolpath && p.toolpath.length) out.push(...collectTabWarnings(p)); });
    currentLang = saved;
    return out;
  });
  const info = await page.evaluate(() => {
    const src = GordixDXF.parse(rawFileData).paths.filter((p) => p.points.length > 1);
    return parts.map((p, i) => ({
      id: p.id,
      layer: p.layer,
      closed_in_file: src[i] ? !!src[i].closed : null,
      nesting_depth: p.nestingDepth,
      method: p.appliedMethod,
      config: p.appliedMethod ? p.jobConfig : null,
      points: p.rawPath.map((q) => [q.x, q.y]),
    }));
  });
  const [dl] = await Promise.all([page.waitForEvent('download'), page.click('#export-gcode')]);
  const tmp = await dl.path();
  const gcode = fs.readFileSync(tmp, 'utf8');
  await page.close();

  const dir = path.join(OUT, c.name);
  fs.mkdirSync(dir, { recursive: true });
  fs.writeFileSync(path.join(dir, 'settings.json'), JSON.stringify({ file: c.file, total_width: c.width, steps: c.steps }, null, 2) + '\n');
  fs.writeFileSync(path.join(dir, 'reference.gcode'), gcode);
  const round = (v) => Math.round(v * 1e6) / 1e6;
  const paths = info.map((p) => ({ ...p, points: p.points.map(([x, y]) => [round(x), round(y)]) }));
  fs.writeFileSync(path.join(dir, 'reference-paths.json'), JSON.stringify({ est_time: est, tab_warnings: tabWarnings, parts: paths }) + '\n');
  return { lines: gcode.split('\n').length, est, warnings: tabWarnings.length };
}

(async () => {
  writeExtraFixtures();
  const only = process.argv.slice(2);
  const browser = await chromium.launch({ channel: 'chrome' });
  try {
    for (const c of CASES) {
      if (only.length && !only.includes(c.name)) continue;
      const r = await runCase(browser, c);
      console.log(`${c.name}: ${r.lines} lines, est ${r.est}, ${r.warnings} tab warnings`);
    }
  } finally {
    await browser.close();
  }
})().catch((e) => {
  console.error(e);
  process.exit(1);
});
