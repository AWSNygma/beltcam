// Generates the draw.html test inputs in this folder.
// Run: node fixtures/draw/make-fixtures.js   (from the test project root)
// Raster images are drawn on a Chrome canvas so the PNG / JPEG / WebP encoders are real.
const fs = require('fs');
const path = require('path');
const { chromium } = require('@playwright/test');

const OUT = __dirname;
const write = (name, data) => fs.writeFileSync(path.join(OUT, name), data);

// Each raster: [file, width, height, mime, drawing ops evaluated in the page]
const RASTERS = [
  // 200x100 white, black 100x50 px rect at (50,25). At 100 mm output width: 0.5 mm/px -> 50 x 25 mm.
  ['square.png', 200, 100, 'image/png', `bg('#fff'); rect('#000', 50, 25, 100, 50);`],
  ['square.jpg', 200, 100, 'image/jpeg', `bg('#fff'); rect('#000', 50, 25, 100, 50);`],
  ['square.webp', 200, 100, 'image/webp', `bg('#fff'); rect('#000', 50, 25, 100, 50);`],
  // Same rect on a fully transparent background (typical logo export).
  ['square-transparent.png', 200, 100, 'image/png', `rect('#000', 50, 25, 100, 50);`],
  // 200x200: black 120 px square (40..160) with a 40 px white hole (80..120). Two contours.
  ['ring.png', 200, 200, 'image/png', `bg('#fff'); rect('#000', 40, 40, 120, 120); rect('#fff', 80, 80, 40, 40);`],
  // Black rect plus a 2x2 speck: the speck is removed by the default 10 px noise filter.
  ['speck.png', 200, 100, 'image/png', `bg('#fff'); rect('#000', 50, 25, 100, 50); rect('#000', 10, 10, 2, 2);`],
  // Left rect black (0), right rect mid grey (150). Threshold 128 sees one shape, 200 sees two.
  ['gray.png', 200, 100, 'image/png', `bg('#fff'); rect('#000', 20, 25, 60, 50); rect('rgb(150,150,150)', 120, 25, 60, 50);`],
  // 200x200, black disc r=60 at the centre. 0.5 mm/px -> radius 30 mm.
  ['circle.png', 200, 200, 'image/png', `bg('#fff'); ctx.fillStyle='#000'; ctx.beginPath(); ctx.arc(100,100,60,0,Math.PI*2); ctx.fill();`],
  // 300x200: a 4 px thin stroke (x 30..270, y 40..44) and a solid 60 px block (120..180, 100..160).
  ['strokes.png', 300, 200, 'image/png', `bg('#fff'); rect('#000', 30, 40, 240, 4); rect('#000', 120, 100, 60, 60);`],
  // All white: nothing to trace.
  ['blank.png', 100, 100, 'image/png', `bg('#fff');`],
];

(async () => {
  const browser = await chromium.launch({ channel: 'chrome' });
  const page = await browser.newPage();
  for (const [name, w, h, mime, ops] of RASTERS) {
    const b64 = await page.evaluate(({ w, h, mime, ops }) => {
      const c = document.createElement('canvas');
      c.width = w; c.height = h;
      const ctx = c.getContext('2d');
      const bg = (col) => { ctx.fillStyle = col; ctx.fillRect(0, 0, w, h); };
      const rect = (col, x, y, rw, rh) => { ctx.fillStyle = col; ctx.fillRect(x, y, rw, rh); };
      eval(ops);
      return c.toDataURL(mime, 1.0).split(',')[1];
    }, { w, h, mime, ops });
    write(name, Buffer.from(b64, 'base64'));
  }
  await browser.close();

  // Not an image at all, with a .png name.
  write('corrupt.png', Buffer.from('this is not a png file\n'.repeat(20)));

  // ---------- SVG ----------
  // 100 x 60 mm page whose drawing fills the whole viewBox (frame rect), so geometry units == mm.
  write('shapes.svg', `<?xml version="1.0" encoding="UTF-8"?>
<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" width="100mm" height="60mm" viewBox="0 0 100 60">
  <defs>
    <rect id="tpl" x="0" y="0" width="6" height="6"/>
  </defs>
  <rect x="0" y="0" width="100" height="60" fill="none" stroke="#000"/>
  <circle cx="20" cy="20" r="10" fill="none" stroke="#000"/>
  <ellipse cx="50" cy="20" rx="12" ry="6" fill="none" stroke="#000"/>
  <line x1="70" y1="10" x2="90" y2="10" stroke="#000"/>
  <polyline points="70,20 80,30 90,20" fill="none" stroke="#000"/>
  <polygon points="10,50 20,40 30,50" fill="none" stroke="#000"/>
  <path d="M40,40 L50,40 L50,50 L40,50 Z m15,0 l10,0 l0,10 l-10,0 z" fill="none" stroke="#000"/>
  <g transform="translate(80,40)"><rect x="0" y="0" width="10" height="10" fill="none" stroke="#000"/></g>
  <use xlink:href="#tpl" x="5" y="5"/>
</svg>
`);
  // Same idea but the drawing (a 30 x 20 rect) sits inside a larger 100 x 100 mm page.
  write('small-on-page.svg', `<svg xmlns="http://www.w3.org/2000/svg" width="100mm" height="100mm" viewBox="0 0 100 100">
  <rect x="10" y="10" width="30" height="20" fill="none" stroke="#000"/>
</svg>
`);
  // No width attribute: page size from viewBox in px (96 dpi): 378 px -> 100.0 mm.
  write('viewbox-only.svg', `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 378 189">
  <rect x="0" y="0" width="378" height="189" fill="none" stroke="#000"/>
</svg>
`);
  write('garbage.svg', 'this is <not an svg');
  write('empty.svg', `<svg xmlns="http://www.w3.org/2000/svg" width="50mm" height="50mm" viewBox="0 0 50 50"></svg>\n`);

  // ---------- DXF ----------
  const dxf = (header, blocks, entities) => {
    const lines = ['0', 'SECTION', '2', 'HEADER', ...header, '0', 'ENDSEC'];
    if (blocks.length) lines.push('0', 'SECTION', '2', 'BLOCKS', ...blocks, '0', 'ENDSEC');
    lines.push('0', 'SECTION', '2', 'ENTITIES', ...entities, '0', 'ENDSEC', '0', 'EOF');
    return lines.join('\n') + '\n';
  };
  const lw = (pts, closed) => {
    const out = ['0', 'LWPOLYLINE', '8', '0', '90', String(pts.length), '70', closed ? '1' : '0'];
    for (const p of pts) {
      out.push('10', String(p[0]), '20', String(p[1]));
      if (p[2]) out.push('42', String(p[2]));
    }
    return out;
  };
  const shapeEntities = (k) => [
    // 1 frame 100 x 50 (closed)
    ...lw([[0, 0], [100 * k, 0], [100 * k, 50 * k], [0, 50 * k]], true),
    // 2 circle centre (25,25) r 10
    '0', 'CIRCLE', '8', '0', '10', String(25 * k), '20', String(25 * k), '30', '0', '40', String(10 * k),
    // 3 arc centre (75,25) r 10, 0..180 deg (open)
    '0', 'ARC', '8', '0', '10', String(75 * k), '20', String(25 * k), '30', '0', '40', String(10 * k), '50', '0', '51', '180',
    // 4 line (60,10)-(90,10) (open)
    '0', 'LINE', '8', '0', '10', String(60 * k), '20', String(10 * k), '30', '0', '11', String(90 * k), '21', String(10 * k), '31', '0',
    // 5 open LWPOLYLINE with bulge 1: semicircle from (40,40) to (50,40)
    ...lw([[40 * k, 40 * k, 1], [50 * k, 40 * k]], false),
    // 6 cubic SPLINE, 4 control points (open)
    '0', 'SPLINE', '8', '0', '70', '8', '71', '3', '72', '8', '73', '4',
    '40', '0', '40', '0', '40', '0', '40', '0', '40', '1', '40', '1', '40', '1', '40', '1',
    '10', String(55 * k), '20', String(30 * k), '30', '0',
    '10', String(60 * k), '20', String(45 * k), '30', '0',
    '10', String(70 * k), '20', String(45 * k), '30', '0',
    '10', String(75 * k), '20', String(30 * k), '30', '0',
    // 7 full ELLIPSE centre (50,15), major axis 8 along X, ratio 0.5
    '0', 'ELLIPSE', '8', '0', '10', String(50 * k), '20', String(15 * k), '30', '0',
    '11', String(8 * k), '21', '0', '31', '0', '40', '0.5', '41', '0', '42', String(Math.PI * 2),
    // 8 INSERT of block SQ (2 x 2 square) at (5,40), scale 2 -> square (5..9, 40..44), top-left area
    '0', 'INSERT', '8', '0', '2', 'SQ', '10', String(5 * k), '20', String(40 * k), '30', '0', '41', '2', '42', '2', '50', '0',
    // 9 R12 POLYLINE/VERTEX closed triangle
    '0', 'POLYLINE', '8', '0', '66', '1', '70', '1', '10', '0', '20', '0', '30', '0',
    '0', 'VERTEX', '8', '0', '10', String(85 * k), '20', String(40 * k), '30', '0',
    '0', 'VERTEX', '8', '0', '10', String(95 * k), '20', String(40 * k), '30', '0',
    '0', 'VERTEX', '8', '0', '10', String(90 * k), '20', String(47 * k), '30', '0',
    '0', 'SEQEND', '8', '0',
  ];
  const sqBlock = (k) => ['0', 'BLOCK', '8', '0', '2', 'SQ', '70', '0', '10', '0', '20', '0', '30', '0', '3', 'SQ',
    ...lw([[0, 0], [2 * k, 0], [2 * k, 2 * k], [0, 2 * k]], true), '0', 'ENDBLK', '8', '0'];

  write('shapes.dxf', dxf(['9', '$ACADVER', '1', 'AC1015', '9', '$INSUNITS', '70', '4'], sqBlock(1), shapeEntities(1)));
  // Same drawing in inches: 100 mm frame -> 3.937 in. With $INSUNITS = 1 it should come out 100 mm wide.
  write('shapes-inch.dxf', dxf(['9', '$ACADVER', '1', 'AC1015', '9', '$INSUNITS', '70', '1'], sqBlock(1 / 25.4), shapeEntities(1 / 25.4)));
  write('empty.dxf', dxf(['9', '$ACADVER', '1', 'AC1015'], [], []));
  write('garbage.dxf', 'hello\nworld\nthis is not a dxf\n');
  console.log('fixtures written to', OUT);
})();
