// Generates the test inputs for tests/vc.spec.js.
// Run: node fixtures/vc/make-fixtures.js   (images are drawn with Chrome's canvas)
const fs = require('fs');
const path = require('path');
const { chromium } = require('@playwright/test');

const OUT = __dirname;
const write = (name, data) => fs.writeFileSync(path.join(OUT, name), data);

// ---------- DXF ----------
const pairs = (arr) => arr.map(([c, v]) => `${c}\n${v}`).join('\n');
function dxf(entities, blocks = '') {
  const parts = [
    pairs([[0, 'SECTION'], [2, 'HEADER'], [9, '$INSUNITS'], [70, 4], [0, 'ENDSEC']]),
  ];
  if (blocks) parts.push(pairs([[0, 'SECTION'], [2, 'BLOCKS']]), blocks, pairs([[0, 'ENDSEC']]));
  parts.push(pairs([[0, 'SECTION'], [2, 'ENTITIES']]), entities, pairs([[0, 'ENDSEC'], [0, 'EOF']]));
  return parts.join('\n') + '\n';
}
function lwpoly(pts, closed = true, layer = '0') {
  const codes = [[0, 'LWPOLYLINE'], [8, layer], [90, pts.length], [70, closed ? 1 : 0]];
  pts.forEach((p) => {
    codes.push([10, p[0]], [20, p[1]]);
    if (p[2]) codes.push([42, p[2]]);
  });
  return pairs(codes);
}
const rect = (x0, y0, x1, y1) => lwpoly([[x0, y0], [x1, y0], [x1, y1], [x0, y1]]);
const circle = (cx, cy, r) => pairs([[0, 'CIRCLE'], [8, '0'], [10, cx], [20, cy], [40, r]]);

// 100 x 100 square, first vertex at (0,0)
write('square.dxf', dxf(rect(0, 0, 100, 100)));

// 100 x 100 frame with a 60 x 4 slot in the middle (slot is nested -> depth 2 -> carved by default)
write('slot.dxf', dxf([rect(0, 0, 100, 100), rect(20, 48, 80, 52)].join('\n')));

// Frame with a 40 mm hole: far too wide for a 6 mm / 90 deg V-bit at 3 mm depth
write('wide-circle.dxf', dxf([rect(0, 0, 100, 100), circle(50, 50, 20)].join('\n')));

// One of every supported entity, laid out left to right. Expected sizes (w x h):
//   CIRCLE r10                         20 x 20
//   ARC r10 0..180                     20 x 10
//   ELLIPSE major 20, ratio 0.5        40 x 20
//   SPLINE cubic Bezier (0,0)(10,20)(20,20)(30,0)  30 x 15
//   LWPOLYLINE stadium with bulges     40 x 20
//   POLYLINE/VERTEX triangle           30 x 20
//   INSERT of 10x10 block, scale 2     20 x 20
//   LINE                               25 x 0
const ents = [
  circle(10, 10, 10),
  pairs([[0, 'ARC'], [8, '0'], [10, 50], [20, 10], [40, 10], [50, 0], [51, 180]]),
  pairs([[0, 'ELLIPSE'], [8, '0'], [10, 100], [20, 10], [11, 20], [21, 0], [40, 0.5], [41, 0], [42, 2 * Math.PI]]),
  pairs([[0, 'SPLINE'], [8, '0'], [70, 8], [71, 3], [72, 8], [73, 4],
    [40, 0], [40, 0], [40, 0], [40, 0], [40, 1], [40, 1], [40, 1], [40, 1],
    [10, 130], [20, 0], [10, 140], [20, 20], [10, 150], [20, 20], [10, 160], [20, 0]]),
  lwpoly([[190, 0], [210, 0, 1], [210, 20], [190, 20, 1]]),
  pairs([[0, 'POLYLINE'], [8, '0'], [66, 1], [70, 1],
    [0, 'VERTEX'], [8, '0'], [10, 240], [20, 0],
    [0, 'VERTEX'], [8, '0'], [10, 270], [20, 0],
    [0, 'VERTEX'], [8, '0'], [10, 255], [20, 20],
    [0, 'SEQEND']]),
  pairs([[0, 'INSERT'], [8, '0'], [2, 'SQ'], [10, 290], [20, 0], [41, 2], [42, 2]]),
  pairs([[0, 'LINE'], [8, '0'], [10, 330], [20, 10], [11, 355], [21, 10]]),
].join('\n');
const blocks = [
  pairs([[0, 'BLOCK'], [8, '0'], [2, 'SQ'], [70, 0], [10, 0], [20, 0]]),
  rect(0, 0, 10, 10),
  pairs([[0, 'ENDBLK']]),
].join('\n');
write('entities.dxf', dxf(ents, blocks));

write('garbage.dxf', 'this is not a dxf file\nat all\n');

// ---------- SVG ----------
// px units (no "mm"), so the app scales by 25.4/96: 96 px = 25.4 mm.
write('shapes.svg', `<?xml version="1.0" encoding="UTF-8"?>
<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" width="1200" height="300">
  <defs>
    <rect id="tile" width="48" height="48"/>
  </defs>
  <rect x="0" y="0" width="96" height="48"/>
  <circle cx="200" cy="48" r="48"/>
  <ellipse cx="350" cy="48" rx="48" ry="24"/>
  <line x1="420" y1="0" x2="516" y2="0"/>
  <polyline points="540,0 588,48 636,0"/>
  <polygon points="660,0 756,0 708,96"/>
  <path d="M 780 0 h 96 v 48 H 780 Z M 800 10 l 20 0 l 0 20 l -20 0 z"/>
  <path d="M 900 48 C 900 0, 996 0, 996 48 Q 948 96 900 48 Z"/>
  <path d="M 1020 48 A 48 48 0 0 1 1116 48 Z"/>
  <g transform="translate(0,150) scale(2)">
    <rect x="0" y="0" width="48" height="24"/>
  </g>
  <use xlink:href="#tile" x="200" y="150"/>
</svg>
`);

// Physical mm units with a viewBox: 1 user unit = 1 mm. The rect is 80 x 30 mm.
write('mm.svg', `<svg xmlns="http://www.w3.org/2000/svg" width="100mm" height="50mm" viewBox="0 0 100 50">
  <rect x="10" y="10" width="80" height="30"/>
</svg>
`);

// Same geometry as square.dxf / slot.dxf / wide-circle.dxf, as SVG (px units). The tests set the
// target width to 100 and reprocess, so 1 user unit becomes exactly 1 mm.
write('square.svg', `<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100">
  <rect x="0" y="0" width="100" height="100"/>
</svg>
`);
write('slot.svg', `<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100">
  <rect x="0" y="0" width="100" height="100"/>
  <rect x="20" y="48" width="60" height="4"/>
</svg>
`);
write('wide-circle.svg', `<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100">
  <rect x="0" y="0" width="100" height="100"/>
  <circle cx="50" cy="50" r="20"/>
</svg>
`);

write('empty.svg', '<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100"></svg>\n');
// Truncated download: one complete rect, then the file stops in the middle of a tag
write('truncated.svg', '<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100">\n  <rect x="0" y="0" width="96" height="48"/>\n  <circle cx="50" cy=\n');
write('not-xml.svg', 'this is plain text, not an SVG document\n');

// ---------- images ----------
(async () => {
  const browser = await chromium.launch({ channel: 'chrome', headless: true });
  const page = await browser.newPage();
  const shots = await page.evaluate(() => {
    const out = {};
    const mk = (w, h, draw) => {
      const c = document.createElement('canvas');
      c.width = w; c.height = h;
      const g = c.getContext('2d');
      g.fillStyle = '#fff'; g.fillRect(0, 0, w, h);
      draw(g);
      return c;
    };
    // 200 x 200, black ring: outer r 80, inner r 72 (8 px wide)
    const ring = mk(200, 200, (g) => {
      g.fillStyle = '#000';
      g.beginPath(); g.arc(100, 100, 80, 0, Math.PI * 2); g.arc(100, 100, 72, 0, Math.PI * 2, true); g.fill();
    });
    out['ring.png'] = ring.toDataURL('image/png');
    out['ring.jpg'] = ring.toDataURL('image/jpeg', 0.95);
    out['ring.webp'] = ring.toDataURL('image/webp', 0.95);
    // 200 x 100 horizontal gradient: black at the left, white at the right
    out['gradient.png'] = mk(200, 100, (g) => {
      const gr = g.createLinearGradient(0, 0, 200, 0);
      gr.addColorStop(0, '#000'); gr.addColorStop(1, '#fff');
      g.fillStyle = gr; g.fillRect(0, 0, 200, 100);
    }).toDataURL('image/png');
    // light-grey square (value 150) on white: invisible at the default threshold 128, visible at 200
    out['grey.png'] = mk(100, 100, (g) => { g.fillStyle = 'rgb(150,150,150)'; g.fillRect(20, 20, 60, 60); }).toDataURL('image/png');
    out['blank.png'] = mk(50, 50, () => {}).toDataURL('image/png');
    return out;
  });
  for (const [name, url] of Object.entries(shots)) write(name, Buffer.from(url.split(',')[1], 'base64'));
  // Not an image at all, but named .png
  write('corrupt.png', Buffer.from('this is not a png file, just text pretending to be one'));
  await browser.close();
  console.log('fixtures written to', OUT);
})();
