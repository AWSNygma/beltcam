// Generates the CNC.html (Cut Converter) test inputs in this folder.
// Run: node fixtures/cnc/make-fixtures.js   (from the tests project root)
// DXF/SVG are plain text; PNG/BMP are encoded here; JPG/WEBP are encoded by Chrome's canvas.
const fs = require('fs');
const path = require('path');
const zlib = require('zlib');

const OUT = __dirname;
const write = (name, data) => fs.writeFileSync(path.join(OUT, name), data);

// ---------------- DXF ----------------
const dxfDoc = (entities, blocks = '') =>
  [
    '0', 'SECTION', '2', 'HEADER', '9', '$INSUNITS', '70', '4', '0', 'ENDSEC',
    ...(blocks ? ['0', 'SECTION', '2', 'BLOCKS', blocks, '0', 'ENDSEC'] : []),
    '0', 'SECTION', '2', 'ENTITIES', entities, '0', 'ENDSEC', '0', 'EOF', '',
  ].join('\n');

const lw = (layer, verts, closed = true) => {
  // verts: [x, y, bulge?]
  const out = ['0', 'LWPOLYLINE', '8', layer, '90', String(verts.length), '70', closed ? '1' : '0'];
  verts.forEach(([x, y, b]) => {
    out.push('10', String(x), '20', String(y));
    if (b) out.push('42', String(b));
  });
  return out.join('\n');
};
const circle = (layer, cx, cy, r, extra = []) =>
  ['0', 'CIRCLE', '8', layer, ...extra, '10', String(cx), '20', String(cy), '40', String(r)].join('\n');

const RECT = lw('Outline', [[0, 0], [100, 0], [100, 50], [0, 50]]);
write('rect.dxf', dxfDoc(RECT));

// 100 x 50 plate (layer Outline) with a dia-20 hole and a 25 x 10 obround slot (layer Holes, bulges).
write('shapes.dxf', dxfDoc([
  RECT,
  circle('Holes', 25, 25, 10),
  lw('Holes', [[65, 20, 0], [80, 20, 1], [80, 30, 0], [65, 30, 1]]),
].join('\n')));

write('pocket.dxf', dxfDoc(lw('0', [[0, 0], [40, 0], [40, 30], [0, 30]])));

// Pocket with an island: 60 x 40 frame and an r=8 circle in the middle.
// DXF circles are counter-clockwise. island-cw has the frame clockwise (opposite winding),
// island-ccw has the frame counter-clockwise (same winding as the circle).
write('island-cw.dxf', dxfDoc([lw('0', [[0, 0], [0, 40], [60, 40], [60, 0]]), circle('0', 30, 20, 8)].join('\n')));
write('island-ccw.dxf', dxfDoc([lw('0', [[0, 0], [60, 0], [60, 40], [0, 40]]), circle('0', 30, 20, 8)].join('\n')));

// Every curve type dxf-curves.js supports, spread out so each bounding box can be checked.
const curves = [
  // ARC r10 centre (10,10) 0..90 deg  -> x 10..20, y 10..20
  ['0', 'ARC', '8', 'Curves', '10', '10', '20', '10', '40', '10', '50', '0', '51', '90'].join('\n'),
  // full ELLIPSE centre (40,10), major 10 along X, ratio 0.5 -> x 30..50, y 5..15
  ['0', 'ELLIPSE', '8', 'Curves', '10', '40', '20', '10', '11', '10', '21', '0', '40', '0.5', '41', '0', '42', '6.283185307179586'].join('\n'),
  // cubic B-spline (clamped Bezier) (60,0) (65,20) (75,20) (80,0) -> x 60..80, y 0..15
  ['0', 'SPLINE', '8', 'Curves', '70', '8', '71', '3', '72', '8', '73', '4',
    ...[0, 0, 0, 0, 1, 1, 1, 1].flatMap((k) => ['40', String(k)]),
    ...[[60, 0], [65, 20], [75, 20], [80, 0]].flatMap(([x, y]) => ['10', String(x), '20', String(y)])].join('\n'),
  // SPLINE with fit points only (90,0) (95,10) (100,0) -> x 90..100, y 0..10
  ['0', 'SPLINE', '8', 'Curves', '70', '8', '71', '3', '74', '3',
    ...[[90, 0], [95, 10], [100, 0]].flatMap(([x, y]) => ['11', String(x), '21', String(y)])].join('\n'),
  // old-style POLYLINE + VERTEX, closed square x 0..10, y 30..40
  ['0', 'POLYLINE', '8', 'Poly', '66', '1', '70', '1', '10', '0', '20', '0',
    ...[[0, 30], [10, 30], [10, 40], [0, 40]].flatMap(([x, y]) => ['0', 'VERTEX', '8', 'Poly', '10', String(x), '20', String(y)]),
    '0', 'SEQEND'].join('\n'),
  // INSERT of block SQ (5x5) scaled x2, 3 columns 15 apart -> x 20..30, 35..45, 50..60, y 30..40
  ['0', 'INSERT', '8', 'Blocks', '2', 'SQ', '10', '20', '20', '30', '41', '2', '42', '2', '50', '0', '70', '3', '71', '1', '44', '15', '45', '0'].join('\n'),
  // INSERT of SQ rotated 45 deg at (80,35) -> x 76.46..83.54, y 35..42.07
  ['0', 'INSERT', '8', 'Blocks', '2', 'SQ', '10', '80', '20', '35', '50', '45'].join('\n'),
  // paper-space circle: must be ignored
  circle('Paper', 200, 200, 50, ['67', '1']),
  // circle with extrusion (0,0,-1): mirrored in X, ends up at x 105..115, y 30..40
  circle('Mirror', -110, 35, 5, ['230', '-1']),
].join('\n');
const blocks = ['0', 'BLOCK', '8', '0', '2', 'SQ', '70', '0', '10', '0', '20', '0', lw('Blocks', [[0, 0], [5, 0], [5, 5], [0, 5]]), '0', 'ENDBLK'].join('\n');
write('curves.dxf', dxfDoc(curves, blocks));

write('empty.dxf', dxfDoc(''));
write('garbage.dxf', 'this is not a DXF file\nat all\n12345\n');
write('vertical-line.dxf', dxfDoc(['0', 'LINE', '8', '0', '10', '10', '20', '0', '11', '10', '21', '40'].join('\n')));
write('notes.txt', 'plain text, not a supported format\n');

// ---------------- SVG ----------------
write('shapes.svg', `<?xml version="1.0" encoding="UTF-8"?>
<svg xmlns="http://www.w3.org/2000/svg" xmlns:inkscape="http://www.inkscape.org/namespaces/inkscape"
     width="100mm" height="60mm" viewBox="0 0 100 60">
  <g id="cut">
    <rect x="0" y="0" width="20" height="10"/>
    <circle cx="35" cy="10" r="5"/>
    <ellipse cx="55" cy="10" rx="8" ry="4"/>
    <line x1="70" y1="5" x2="80" y2="15"/>
    <polyline points="85,0 100,0 100,15"/>
    <polygon points="0,30 10,30 5,40"/>
  </g>
  <g inkscape:label="Engrave">
    <path d="M20 30 L30 30 H35 V40 h-15 z"/>
    <path d="M40 30 C40 40 50 40 50 30 S60 20 60 30"/>
    <path d="M65 30 Q70 40 75 30 T85 30"/>
    <path d="M90 35 a5 5 0 1 0 10 0 a5 5 0 1 0 -10 0 z"/>
    <path d="M0 50 h10 v10 h-10 z m15 0 h10 v10 h-10 z"/>
  </g>
  <g transform="translate(40 45) scale(2)">
    <rect x="0" y="0" width="5" height="5"/>
  </g>
</svg>
`);

const unitSvg = (attrs, vbW = 100, vbH = 50) =>
  `<svg xmlns="http://www.w3.org/2000/svg" ${attrs}><rect x="0" y="0" width="${vbW}" height="${vbH}"/></svg>\n`;
write('units-mm.svg', unitSvg('width="100mm" height="50mm" viewBox="0 0 100 50"'));
write('units-cm.svg', unitSvg('width="5cm" height="2.5cm" viewBox="0 0 100 50"'));
write('units-in.svg', unitSvg('width="2in" height="1in" viewBox="0 0 100 50"'));
write('units-px.svg', unitSvg('width="192px" height="96px" viewBox="0 0 100 50"'));
write('units-none.svg', unitSvg('width="192" height="96" viewBox="0 0 100 50"'));
write('units-viewbox.svg', unitSvg('viewBox="0 0 96 48"', 96, 48));
write('units-percent.svg', unitSvg('width="100%" viewBox="0 0 192 96"', 192, 96));
// 100 mm document with a 30 x 30 mm square in the middle (35 mm margins all round).
write('margin.svg', `<svg xmlns="http://www.w3.org/2000/svg" width="100mm" height="100mm" viewBox="0 0 100 100"><rect x="35" y="35" width="30" height="30"/></svg>\n`);
write('broken.svg', '<svg xmlns="http://www.w3.org/2000/svg"><rect x="0" y="0" width="10" height="10"\n');

// ---------------- Bitmaps ----------------
function raster(w, h, paint) {
  const px = new Uint8Array(w * h * 3).fill(255);
  paint((x0, y0, x1, y1, v) => {
    for (let y = y0; y < y1; y++) for (let x = x0; x < x1; x++) px.fill(v, (y * w + x) * 3, (y * w + x) * 3 + 3);
  });
  return { w, h, px };
}
const CRC = (() => {
  const t = new Uint32Array(256);
  for (let n = 0; n < 256; n++) { let c = n; for (let k = 0; k < 8; k++) c = c & 1 ? 0xedb88320 ^ (c >>> 1) : c >>> 1; t[n] = c >>> 0; }
  return (buf) => { let c = 0xffffffff; for (const b of buf) c = t[(c ^ b) & 0xff] ^ (c >>> 8); return (c ^ 0xffffffff) >>> 0; };
})();
function png({ w, h, px }) {
  const chunk = (type, data) => {
    const len = Buffer.alloc(4); len.writeUInt32BE(data.length);
    const td = Buffer.concat([Buffer.from(type), data]);
    const crc = Buffer.alloc(4); crc.writeUInt32BE(CRC(td));
    return Buffer.concat([len, td, crc]);
  };
  const ihdr = Buffer.alloc(13);
  ihdr.writeUInt32BE(w, 0); ihdr.writeUInt32BE(h, 4); ihdr[8] = 8; ihdr[9] = 2;
  const raw = Buffer.alloc((w * 3 + 1) * h);
  for (let y = 0; y < h; y++) Buffer.from(px.buffer, y * w * 3, w * 3).copy(raw, y * (w * 3 + 1) + 1);
  return Buffer.concat([Buffer.from([137, 80, 78, 71, 13, 10, 26, 10]), chunk('IHDR', ihdr), chunk('IDAT', zlib.deflateSync(raw)), chunk('IEND', Buffer.alloc(0))]);
}
function bmp({ w, h, px }) {
  const row = Math.ceil((w * 3) / 4) * 4, size = 54 + row * h, b = Buffer.alloc(size);
  b.write('BM', 0); b.writeUInt32LE(size, 2); b.writeUInt32LE(54, 10); b.writeUInt32LE(40, 14);
  b.writeInt32LE(w, 18); b.writeInt32LE(h, 22); b.writeUInt16LE(1, 26); b.writeUInt16LE(24, 28); b.writeUInt32LE(row * h, 34);
  for (let y = 0; y < h; y++) for (let x = 0; x < w; x++) {
    const s = (y * w + x) * 3, d = 54 + (h - 1 - y) * row + x * 3;
    b[d] = px[s + 2]; b[d + 1] = px[s + 1]; b[d + 2] = px[s];
  }
  return b;
}

// 200 x 100 px: black 160 x 60 frame (x 20..180, y 20..80) with a 40 x 20 white hole (x 80..120, y 40..60).
const frame = raster(200, 100, (r) => { r(20, 20, 180, 80, 0); r(80, 40, 120, 60, 255); });
write('rect-hole.png', png(frame));
// Black square (x 20..80) and mid-grey (160) square (x 120..180), both y 20..80.
write('two-gray.png', png(raster(200, 100, (r) => { r(20, 20, 80, 80, 0); r(120, 20, 180, 80, 160); })));
write('blank.png', png(raster(50, 50, () => {})));
// 100 x 50 px with a black 80 x 30 rectangle (x 10..90, y 10..40).
const small = raster(100, 50, (r) => r(10, 10, 90, 40, 0));
write('rect.bmp', bmp(small));

(async () => {
  const { chromium } = require('@playwright/test');
  const browser = await chromium.launch({ channel: 'chrome' });
  const page = await browser.newPage();
  for (const [name, mime] of [['rect.jpg', 'image/jpeg'], ['rect.webp', 'image/webp']]) {
    const b64 = await page.evaluate((mime) => {
      const c = document.createElement('canvas'); c.width = 100; c.height = 50;
      const g = c.getContext('2d'); g.fillStyle = '#fff'; g.fillRect(0, 0, 100, 50); g.fillStyle = '#000'; g.fillRect(10, 10, 80, 30);
      return c.toDataURL(mime, 0.95).split(',')[1];
    }, mime);
    write(name, Buffer.from(b64, 'base64'));
  }
  await browser.close();
  console.log('fixtures written to', OUT);
})();
