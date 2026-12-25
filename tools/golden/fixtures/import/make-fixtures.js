// Extra import fixtures for beltcam-import (the other folders are copies of the web test suite).
// Run: node tools/golden/fixtures/import/make-fixtures.js
const fs = require('fs');
const path = require('path');
const dir = __dirname;
const write = (name, text) => fs.writeFileSync(path.join(dir, name), text);

// ---- blocks.dxf: nested blocks, arrays, rotation, negative scale, extrusion -1, partial and
// mirrored ellipses, NURBS (closed, rational), fit-point spline, bulged POLYLINE, layers and
// colours, paper space, an unsupported entity and a 3D mesh. CRLF line endings, mm.
const T = Math.PI * 2;
const lw = (layer, pts, closed, extra = []) => {
  const out = ['0', 'LWPOLYLINE', '8', layer, ...extra, '90', String(pts.length), '70', closed ? '1' : '0'];
  for (const p of pts) {
    out.push('10', String(p[0]), '20', String(p[1]));
    if (p[2]) out.push('42', String(p[2]));
  }
  return out;
};
const blocks = [
  '0', 'BLOCK', '8', '0', '2', 'BOLT', '70', '0', '10', '2', '20', '2',
  '0', 'CIRCLE', '8', '0', '10', '2', '20', '2', '40', '1.5',
  '0', 'LINE', '8', '0', '62', '0', '10', '0', '20', '2', '11', '4', '21', '2',
  '0', 'ENDBLK',
  '0', 'BLOCK', '8', '0', '2', 'PLATE', '70', '0', '10', '0', '20', '0',
  ...lw('0', [[0, 0], [20, 0, 0.4142135623730951], [24, 4], [24, 10], [0, 10]], true),
  '0', 'INSERT', '8', '0', '2', 'BOLT', '10', '3', '20', '3',
  '0', 'INSERT', '8', 'Engrave', '2', 'BOLT', '10', '17', '20', '5', '41', '0.5', '42', '0.5', '50', '45',
  '0', 'ENDBLK',
];
const ents = [
  '0', 'INSERT', '8', 'Cut', '2', 'PLATE', '10', '10', '20', '10', '50', '30',
  '0', 'INSERT', '8', 'Cut', '2', 'PLATE', '10', '80', '20', '10', '41', '-1', '42', '1',
  '0', 'INSERT', '8', 'Engrave', '2', 'BOLT', '10', '10', '20', '50', '50', '90', '70', '3', '71', '2', '44', '8', '45', '6',
  '0', 'ARC', '8', 'Engrave', '62', '3', '230', '-1', '10', '-90', '20', '60', '40', '5', '50', '0', '51', '180',
  ...lw('Engrave', [[-100, 70, 0.5], [-110, 70], [-110, 75]], false, ['230', '-1']),
  '0', 'ELLIPSE', '8', 'Cut', '10', '130', '20', '20', '11', '10', '21', '0', '40', '0.4', '41', '0.5', '42', '2.5',
  '0', 'ELLIPSE', '8', 'Cut', '10', '130', '20', '40', '11', '10', '21', '0', '230', '-1', '40', '0.4', '41', '0.5', '42', '2.5',
  '0', 'SPLINE', '8', 'Cut', '70', '1', '71', '3', '72', '9', '73', '5',
  ...[0, 0, 0, 0, 0.5, 1, 1, 1, 1].flatMap((k) => ['40', String(k)]),
  ...[[150, 40], [160, 50], [170, 40], [160, 30], [150, 40]].flatMap((p) => ['10', String(p[0]), '20', String(p[1])]),
  '0', 'SPLINE', '8', 'Cut', '70', '8', '71', '2', '72', '6', '73', '3',
  ...[0, 0, 0, 1, 1, 1].flatMap((k) => ['40', String(k)]),
  '41', '1', '41', String(Math.SQRT1_2), '41', '1',
  ...[[160, 60], [160, 70], [150, 70]].flatMap((p) => ['10', String(p[0]), '20', String(p[1])]),
  '0', 'SPLINE', '8', 'Cut', '70', '1', '71', '3', '74', '4',
  ...[[180, 10], [190, 20], [200, 10], [190, 0]].flatMap((p) => ['11', String(p[0]), '21', String(p[1])]),
  '0', 'POLYLINE', '8', 'Cut', '66', '1', '70', '1', '10', '0', '20', '0',
  '0', 'VERTEX', '8', 'Cut', '10', '100', '20', '60', '42', '-1',
  '0', 'VERTEX', '8', 'Cut', '10', '110', '20', '60',
  '0', 'VERTEX', '8', 'Cut', '10', '110', '20', '70', '42', '0.25',
  '0', 'VERTEX', '8', 'Cut', '10', '100', '20', '70',
  '0', 'SEQEND', '8', 'Cut',
  '0', 'POLYLINE', '8', 'Cut', '66', '1', '70', '16', '71', '2', '72', '2',
  '0', 'VERTEX', '10', '0', '20', '0', '0', 'VERTEX', '10', '1', '20', '0',
  '0', 'VERTEX', '10', '0', '20', '1', '0', 'VERTEX', '10', '1', '20', '1', '0', 'SEQEND',
  '0', 'TEXT', '8', 'Engrave', '10', '0', '20', '0', '40', '5', '1', 'Hello',
  '0', 'CIRCLE', '8', 'Cut', '67', '1', '10', '300', '20', '300', '40', '50',
  '0', 'LINE', '8', 'Engrave', '420', '16744448', '10', '0', '20', '90', '11', '40', '21', '90',
];
const dxf = [
  '0', 'SECTION', '2', 'HEADER', '9', '$ACADVER', '1', 'AC1015', '9', '$INSUNITS', '70', '4', '0', 'ENDSEC',
  '0', 'SECTION', '2', 'TABLES', '0', 'TABLE', '2', 'LAYER', '70', '3',
  '0', 'LAYER', '2', '0', '70', '0', '62', '7',
  '0', 'LAYER', '2', 'Cut', '70', '0', '62', '1',
  '0', 'LAYER', '2', 'Engrave', '70', '0', '62', '-5',
  '0', 'ENDTAB', '0', 'ENDSEC',
  '0', 'SECTION', '2', 'BLOCKS', ...blocks, '0', 'ENDSEC',
  '0', 'SECTION', '2', 'ENTITIES', ...ents, '0', 'ENDSEC', '0', 'EOF',
];
write('blocks.dxf', dxf.join('\r\n') + '\r\n');

// ---- unitless.dxf: no HEADER section at all (no $INSUNITS).
write('unitless.dxf', [
  '0', 'SECTION', '2', 'ENTITIES',
  ...lw('0', [[0, 0], [80, 0], [80, 40], [0, 40]], true),
  '0', 'CIRCLE', '8', '0', '10', '40', '20', '20', '40', '10',
  '0', 'ENDSEC', '0', 'EOF',
].join('\n') + '\n');

// ---- units-pt.svg: width in points (72 pt = 1 in): 144 pt = 50.8 mm.
write('units-pt.svg', '<svg xmlns="http://www.w3.org/2000/svg" width="144pt" height="72pt" viewBox="0 0 100 50">'
  + '<rect x="0" y="0" width="100" height="50"/></svg>\n');

// ---- features.svg: rounded rects, nested transforms (rotate, skew matrix, scale), <use> of a
// <defs> group, Inkscape layers, every path command (relative, implicit repeats, S/T
// reflections, arcs), open and closed paths, a viewBox with an offset origin.
write('features.svg', `<?xml version="1.0" encoding="UTF-8"?>
<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink"
     xmlns:inkscape="http://www.inkscape.org/namespaces/inkscape"
     width="120mm" height="80mm" viewBox="10 10 120 80">
  <defs>
    <g id="mark"><circle cx="0" cy="0" r="3" fill="none" stroke="#000"/><line x1="-4" y1="0" x2="4" y2="0" stroke="#000"/></g>
  </defs>
  <g id="layer1" inkscape:groupmode="layer" inkscape:label="Cut">
    <rect x="15" y="15" width="30" height="20" rx="4" ry="2" fill="none" stroke="#ff0000"/>
    <g id="g7" transform="translate(70 25) rotate(30)">
      <rect x="-10" y="-5" width="20" height="10" fill="none" stroke="#0000ff"/>
    </g>
  </g>
  <g inkscape:label="Engrave" transform="matrix(1 0 0.2 1 0 0)">
    <path d="M20 50 l10 0 0 10 -10 0 z" fill="none" stroke="#000"/>
    <path d="M40 50 c0 10 10 10 10 0 s10 -10 10 0" fill="none" stroke="#000"/>
    <path d="M70 50 q5 10 10 0 t10 0" fill="none" stroke="#000"/>
    <path d="M100 55 A5 3 30 1 1 110 55" fill="none" stroke="#000"/>
  </g>
  <g id="marks">
    <use xlink:href="#mark" x="30" y="75"/>
    <use xlink:href="#mark" transform="translate(60 75) scale(1.5)"/>
  </g>
  <g transform="scale(0.5)"><g transform="translate(160 150)"><ellipse cx="20" cy="10" rx="10" ry="5" fill="none" stroke="#000"/></g></g>
  <polyline points="100,70 110,80 120,70" fill="none" stroke="#000"/>
</svg>
`);
console.log('wrote blocks.dxf, unitless.dxf, units-pt.svg, features.svg');
