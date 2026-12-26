// End-to-end test of the built web app (trunk build --release --dist <dir>) in Google Chrome:
// loads it from a local server, opens a DXF through the browser's file picker, makes a laser
// job, downloads the G-code, then goes offline and checks the app still starts from its cache.
//
// Usage: node tools/web-e2e/e2e.js <dist dir> <out dir>    (needs: npm i in tools/golden)
const { chromium } = require('../golden/node_modules/playwright');
const http = require('http'), fs = require('fs'), path = require('path');
const root = path.resolve(process.argv[2] || 'dist');
const out = path.resolve(process.argv[3] || '/tmp/beltcam-web-e2e');
fs.mkdirSync(out, { recursive: true });
const fixture = path.resolve(__dirname, '../golden/fixtures/cnc/rect.dxf');
const types = { '.html': 'text/html', '.js': 'text/javascript', '.wasm': 'application/wasm', '.json': 'application/json', '.svg': 'image/svg+xml' };
const srv = http.createServer((q, r) => {
  const f = path.join(root, q.url === '/' ? 'index.html' : decodeURIComponent(q.url.split('?')[0]));
  if (!f.startsWith(root) || !fs.existsSync(f)) { r.writeHead(404); return r.end(); }
  r.writeHead(200, { 'content-type': types[path.extname(f)] || 'application/octet-stream' });
  fs.createReadStream(f).pipe(r);
});
const fail = (msg) => { console.error('FAIL:', msg); process.exit(1); };
setTimeout(() => fail('timed out'), 180000);

srv.listen(0, async () => {
  const url = `http://127.0.0.1:${srv.address().port}/`;
  const b = await chromium.launch({ channel: 'chrome' });
  const ctx = await b.newContext({ viewport: { width: 1400, height: 900 }, acceptDownloads: true, locale: 'en-US' });
  const p = await ctx.newPage();
  const errs = [];
  p.on('pageerror', (e) => errs.push(e.message));
  p.on('console', (m) => m.type() === 'error' && errs.push(m.text()));
  const started = () => p.waitForFunction(() => !document.getElementById('loading'), null, { timeout: 60000 });

  await p.goto(url); await started();
  await p.evaluate(() => navigator.serviceWorker.ready);
  const cached = await p.evaluate(async () => {
    const k = await caches.keys();
    return (await (await caches.open(k[0])).keys()).map((r) => new URL(r.url).pathname);
  });
  if (!cached.some((c) => c.endsWith('.wasm'))) fail('wasm not cached: ' + cached);

  // Screen positions are those of a 1400 x 900 window with the default layout.
  await p.mouse.click(113, 12); await p.waitForTimeout(400);                     // Cut tab
  const [chooser] = await Promise.all([p.waitForEvent('filechooser'), p.mouse.click(63, 65)]);
  await chooser.setFiles(fixture); await p.waitForTimeout(1200);                 // Browse File…
  await p.mouse.click(74, 487); await p.waitForTimeout(400);                     // Select: All
  await p.mouse.click(1219, 126); await p.waitForTimeout(500);                   // Process Mode
  await p.mouse.click(1223, 177); await p.waitForTimeout(800);                   // Laser Cutting
  await p.screenshot({ path: path.join(out, 'cut-laser.png') });
  const [dl] = await Promise.all([p.waitForEvent('download', { timeout: 15000 }), p.mouse.click(1087, 410)]);
  const saved = path.join(out, dl.suggestedFilename());
  await dl.saveAs(saved);
  const gcode = fs.readFileSync(saved, 'utf8');
  if (dl.suggestedFilename() !== 'rect.gcode') fail('file name ' + dl.suggestedFilename());
  if (!/^; CNC V4\.0\nG21\nG90\n/.test(gcode) || !gcode.includes('M03 S255') || !gcode.includes('M05')) fail('unexpected G-code:\n' + gcode);
  if (errs.length) fail('page errors: ' + JSON.stringify(errs));

  await ctx.setOffline(true); srv.close();
  await p.reload(); await started(); await p.waitForTimeout(800);
  await p.screenshot({ path: path.join(out, 'offline.png') });
  console.log(`OK: cached ${cached.length} files, downloaded ${saved} (${gcode.length} bytes), offline reload worked`);
  await b.close(); process.exit(0);
});
