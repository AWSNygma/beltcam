#!/usr/bin/env node
// Captures reference output from GORDIX Studio's G-code Adjuster (Gcodetrans.html) and
// Parameters Guide (params.html) for the parity tests of crates/beltcam-gcode.
//
//   cd tools/golden && node gcode.js            # all cases
//   GORDIX_STUDIO_DIR=/path/to/site node gcode.js
//
// For every Adjuster case it writes crates/beltcam-gcode/tests/golden/<case>/:
//   input.gcode          the file that was loaded
//   settings.json        the page's field values when the file was downloaded
//   reference.gcode      the downloaded file
//   reference-page.json  what the page showed: detected values, time, bounds, tab warnings
// and for the Parameters Guide crates/beltcam-gcode/tests/golden/params/reference.json.
//
// The pages run in the installed Google Chrome with every network request blocked.
const fs = require('fs');
const os = require('os');
const path = require('path');
const { chromium } = require('playwright');

const SITE = process.env.GORDIX_STUDIO_DIR || path.join(os.homedir(), 'Documents', 'gordix-studio-offline');
const ROOT = path.resolve(__dirname, '..', '..');
const FIX = path.join(__dirname, 'fixtures', 'gcodetrans');
const OUT = path.join(ROOT, 'crates', 'beltcam-gcode', 'tests', 'golden');

// Settings are applied in order: checkboxes first so their fields are visible.
// `center: true` clicks Auto Center after the settings (it reads scale and rotation).
const CASES = [
  { name: 'square_default', file: 'square.gcode', set: {} },
  { name: 'rect_default', file: 'rect_300x100.gcode', set: {} },
  { name: 'circle_default', file: 'circle_ij.nc', set: {} },
  { name: 'arc_r_default', file: 'arc_r.gcode', set: {} },
  { name: 'inch_default', file: 'inch.txt', set: {} },
  { name: 'garbage_default', file: 'garbage.gcode', set: {} },
  { name: 'fine_res05', file: 'fine_steps.gcode', set: { resInput: 0.5 } },
  { name: 'square_transform', file: 'square.gcode', set: { scaleInput: 2, offsetX: 5, offsetY: -5, rotationInput: 90 } },
  { name: 'circle_transform', file: 'circle_ij.nc', set: { scaleInput: 2, rotationInput: 90 } },
  { name: 'square_center', file: 'square.gcode', set: { scaleInput: 2 }, center: true },
  { name: 'square_center_rot90', file: 'square.gcode', set: { rotationInput: 90 }, center: true },
  { name: 'square_depth_6_3', file: 'square.gcode', set: { thickEnable: true, targetThickInput: 6, targetLayersInput: 3 } },
  { name: 'square_feed', file: 'square.gcode', set: { feedrateEnable: true, targetFeedrateInput: 1500, targetZFeedrateInput: 200 } },
  { name: 'square_retract12', file: 'square.gcode', set: { retractEnable: true, retractHeightInput: 12 } },
  { name: 'rect_tabs', file: 'rect_300x100.gcode', set: { tabEnable: true } },
  { name: 'rect_tabs_w20_h2', file: 'rect_300x100.gcode', set: { tabEnable: true, tabWidthInput: 20, tabHeightInput: 2 } },
  { name: 'rect_tabs_h6', file: 'rect_300x100.gcode', set: { tabEnable: true, tabHeightInput: 6 } },
  { name: 'small_tabs', file: 'small_4mm.gcode', set: { tabEnable: true } },
  { name: 'tiny_tabs', file: 'tiny_1mm.gcode', set: { tabEnable: true } },
  { name: 'rapids_depth', file: 'rapids_only.gcode', set: { thickEnable: true } },
  { name: 'circle_tabs', file: 'circle_ij.nc', set: { tabEnable: true } },
  {
    name: 'rect_combo',
    file: 'rect_300x100.gcode',
    set: {
      scaleInput: 1.5, offsetX: 20, offsetY: 10, rotationInput: 30,
      thickEnable: true, targetThickInput: 9, targetLayersInput: 3,
      feedrateEnable: true, targetFeedrateInput: 1200, targetZFeedrateInput: 250,
      retractEnable: true, retractHeightInput: 2,
      tabEnable: true, tabWidthInput: 6, tabHeightInput: 3,
    },
  },
  { name: 'relative_g91', file: 'relative_g91.gcode', set: {} },
  { name: 'laser_s_offset', file: 'laser_s.gcode', set: { offsetX: 5 } },
  { name: 'two_parts_default', file: 'two_parts.gcode', set: {} },
  { name: 'two_parts_depth', file: 'two_parts.gcode', set: { thickEnable: true, targetThickInput: 6, targetLayersInput: 3 } },
  { name: 'quarters_r_tabs', file: 'quarters_r.gcode', set: { tabEnable: true } },
  {
    name: 'rounded_rect_tabs_rot',
    file: 'rounded_rect.gcode',
    set: { scaleInput: 0.8, offsetX: 10, offsetY: 10, rotationInput: 45, tabEnable: true },
  },
];

const FIELDS = [
  'scaleInput', 'offsetX', 'offsetY', 'rotationInput', 'resInput',
  'thickEnable', 'origThickInput', 'targetThickInput', 'targetLayersInput',
  'feedrateEnable', 'targetFeedrateInput', 'targetZFeedrateInput',
  'retractEnable', 'retractHeightInput',
  'tabEnable', 'tabWidthInput', 'tabHeightInput',
];

async function offlinePage(browser) {
  const page = await browser.newPage();
  await page.route('**/*', (route) => (/^(file|data|blob):/.test(route.request().url()) ? route.continue() : route.abort()));
  page.on('pageerror', (e) => console.error('page error:', e.message));
  return page;
}

function fileUrl(name) {
  return 'file://' + path.join(SITE, name);
}

function writeJson(file, value) {
  fs.mkdirSync(path.dirname(file), { recursive: true });
  fs.writeFileSync(file, JSON.stringify(value, null, 2) + '\n');
}

async function readFields(page) {
  return page.evaluate((ids) => {
    const o = {};
    for (const id of ids) {
      const el = document.getElementById(id);
      o[id] = el.type === 'checkbox' ? el.checked : el.value;
    }
    return o;
  }, FIELDS);
}

async function pageState(page) {
  return page.evaluate(() => {
    const n = (id) => {
      const t = document.getElementById(id).innerText;
      return t === '-' ? null : parseFloat(t);
    };
    const box = document.getElementById('tabWarning');
    const warnings = box.classList.contains('hidden')
      ? []
      : [...box.querySelectorAll('div')].slice(1).map((d) => d.innerText.replace(/^•\s*/, ''));
    return {
      time: document.getElementById('timeEst').innerText,
      bounds: { minX: n('bMinX'), maxX: n('bMaxX'), minY: n('bMinY'), maxY: n('bMaxY'), minZ: n('bMinZ'), maxZ: n('bMaxZ') },
      metricAlert: !document.getElementById('metricAlert').classList.contains('hidden'),
      tabWarnings: warnings,
    };
  });
}

async function captureAdjuster(browser) {
  for (const c of CASES) {
    const page = await offlinePage(browser);
    await page.goto(fileUrl('Gcodetrans.html'));
    await page.waitForLoadState('load');
    await page.locator('.gx-lang-btn[data-lang="en"]').click();

    const input = path.join(FIX, c.file);
    const text = fs.readFileSync(input, 'utf8');
    await page.setInputFiles('#fileInput', input);
    const first = text.split('\n')[0];
    await page.waitForFunction((f) => typeof originalGcode === 'string' && originalGcode.split('\n')[0] === f, first);
    const detected = await readFields(page);

    for (const [id, v] of Object.entries(c.set)) {
      if (typeof v === 'boolean') await page.locator('#' + id).setChecked(v);
      else await page.fill('#' + id, String(v));
    }
    await page.click(c.center ? '#centerBtn' : '#applyBtn');
    await page.waitForTimeout(50);
    const state = await pageState(page);
    const settings = { file: c.file, autoCenter: !!c.center, ...(await readFields(page)) };

    let dialog = null;
    page.on('dialog', (d) => {
      dialog = d.message();
      d.accept();
    });
    const [dl] = await Promise.all([page.waitForEvent('download'), page.click('#downloadBtn')]);
    const dir = path.join(OUT, c.name);
    fs.mkdirSync(dir, { recursive: true });
    await dl.saveAs(path.join(dir, 'reference.gcode'));
    fs.copyFileSync(input, path.join(dir, 'input.gcode'));
    writeJson(path.join(dir, 'settings.json'), settings);
    writeJson(path.join(dir, 'reference-page.json'), {
      detectedOnLoad: {
        origThick: detected.origThickInput,
        targetThick: detected.targetThickInput,
        layers: detected.targetLayersInput,
        xyFeed: detected.targetFeedrateInput,
        zFeed: detected.targetZFeedrateInput,
      },
      ...state,
      downloadName: dl.suggestedFilename(),
      confirmDialog: dialog,
    });
    console.log('gcodetrans', c.name, state.time, state.tabWarnings.length ? `${state.tabWarnings.length} warnings` : '');
    await page.close();
  }
}

const MATERIALS = ['softwood', 'plywood', 'hardwood', 'toolingboard', 'acrylic', 'doublecolor', 'aluminum'];
const DIAMETERS = [1, 2, 3.175, 4.5, 6.35, 7];
const CUTTERS = ['upcut', 'downcut', 'straight'];

async function captureParams(browser) {
  const page = await offlinePage(browser);
  await page.goto(fileUrl('params.html'));
  await page.waitForLoadState('load');
  await page.click('.gx-lang-btn[data-lang="en"]');
  const read = () =>
    page.evaluate(() => ({
      dial: document.getElementById('out-dial').innerText,
      rpm: document.getElementById('out-rpm').innerText,
      feed: document.getElementById('out-feed').innerText,
      doc: document.getElementById('out-doc').innerText,
      diameterText: document.getElementById('calc-diameter-val').innerText,
      warning: !document.getElementById('out-limit-warning').classList.contains('hidden'),
      warningText: document.getElementById('out-limit-warning').innerText,
      tip: document.getElementById('out-tip-desc').innerText,
    }));

  const defaults = [];
  const calculator = [];
  const tips = {};
  for (const m of MATERIALS) {
    await page.selectOption('#calc-material', m);
    const active = await page.evaluate(() => ({
      diameter: document.getElementById('calc-diameter').value,
      flutes: [1, 2, 3, 4].find((i) => /border-orange-500/.test(document.getElementById('flute-' + i).className)),
      cutter: ['upcut', 'downcut', 'straight'].find((t) => /border-orange-500/.test(document.getElementById('cutter-' + t).className)),
    }));
    defaults.push({ material: m, ...active, ...(await read()) });
    for (const d of DIAMETERS) {
      await page.locator('#calc-diameter').fill(String(d));
      for (let z = 1; z <= 4; z++) {
        await page.click('#flute-' + z);
        for (const c of CUTTERS) {
          await page.click('#cutter-' + c);
          const r = await read();
          tips[c] = r.tip;
          calculator.push({
            material: m, diameter: d, flutes: z, cutter: c,
            dial: r.dial, rpm: r.rpm, feed: r.feed, doc: r.doc, diameterText: r.diameterText, warning: r.warning,
          });
        }
      }
    }
    console.log('params', m, calculator.length);
  }

  const referenceTable = await page.evaluate(() =>
    [...document.querySelectorAll('#content-cnc table tbody tr')].map((tr) => {
      const td = [...tr.querySelectorAll('td')];
      const speed = td[2];
      return {
        cells: td.map((x) => x.innerText.replace(/\s+/g, ' ').trim()),
        rpm: speed.getAttribute('data-rpm').replace(/<br>/g, ' ').replace(/\s+/g, ' '),
        dial: speed.getAttribute('data-dial').replace(/<br>/g, ' ').replace(/\s+/g, ' '),
      };
    }),
  );

  await page.click('#tab-laser');
  const laser = {};
  for (const lang of ['en', 'zh', 'ja']) {
    await page.click(`.gx-lang-btn[data-lang="${lang}"]`);
    for (const f of ['cut', 'engrave']) {
      await page.click('#filter-' + f);
      laser[`${f}_${lang}`] = await page.locator('#laser-table-body tr').evaluateAll((trs) =>
        trs.map((tr) => [...tr.children].map((td) => td.innerText.trim())),
      );
    }
  }
  // One calculator result per line keeps the file small and diffable.
  const file = path.join(OUT, 'params', 'reference.json');
  fs.mkdirSync(path.dirname(file), { recursive: true });
  const rest = JSON.stringify({ defaults, tips, referenceTable, laser }, null, 2);
  const calc = '  "calculator": [\n' + calculator.map((c) => '    ' + JSON.stringify(c)).join(',\n') + '\n  ],\n';
  fs.writeFileSync(file, '{\n' + calc + rest.slice(2) + '\n');
  await page.close();
}

(async () => {
  const browser = await chromium.launch({ channel: 'chrome' });
  try {
    await captureAdjuster(browser);
    await captureParams(browser);
  } finally {
    await browser.close();
  }
})().catch((e) => {
  console.error(e);
  process.exit(1);
});
