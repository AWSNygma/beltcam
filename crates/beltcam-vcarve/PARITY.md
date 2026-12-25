# beltcam-vcarve: parity with GORDIX Studio `vc.html`

Reference: GORDIX Studio's "V-Carve & Grayscale Relief Tool 2.0" (`vc.html`, MIT, © GORDIX || cubiio),
offline copy in `~/Documents/gordix-studio-offline`.

## How the reference is captured

`tools/golden/vcarve.js` (Node + Playwright, installed Chrome) opens `vc.html`, loads a fixture
from `tools/golden/fixtures/vc/`, sets the job panel the way `vc.spec.js` does, presses
**Update Toolpath** and **Download**, and writes `tests/golden/<case>/`:

- `settings.json`: what was typed, the page's resulting `jobConfig`, the estimated time it
  showed, the depth/stepover hints, and the message-box text when it refused;
- `reference.gcode`: the downloaded file (absent when the page refused);
- `reference-paths.json`: the outlines the page carved from (after its import, centring and group
  scale), or for relief the image area in mm and 65 grey values read from the page's canvas.

The page's DXF import is broken (`p.forEach is not a function`, TEST_REPORT.md), so captures
use SVG and bitmap inputs only. The crate takes paths, not files, so DXF geometry needs no
separate case: it reaches this crate as the same `Path`s.

Re-capture: `cd tools/golden && node vcarve.js [case ...]` (about 20 s for all cases).

## Cases (24)

| Case | Input | What it covers |
|---|---|---|
| `vc-slot-v90` | slot.svg @100 mm | defaults: 6 mm 90° V-bit, depth 3; 4 mm slot → Z −2.000 |
| `vc-slot-v120` | slot.svg | 120°: depth 3 limited to the cone (1.73); Z −1.155 |
| `vc-slot-v60-d5` | slot.svg | 60°, depth 5; Z −3.464 |
| `vc-slot-ball6` | slot.svg | 6 mm ball nose, depth 3; Z −0.764 |
| `vc-slot-res01-f800` | slot.svg | resolution 0.1, feed 800 |
| `vc-slot-res05` | slot.svg | resolution 0.5 |
| `vc-slot-scale05` | slot.svg | group resized to 50 mm (slot 30 × 2) |
| `vc-square5-odd` | square.svg @5 mm | inverted (odd levels): X-shaped medial axis into four corners |
| `vc-shapes` | shapes.svg (auto width) | 12 mixed SVG elements; only the nested square is carved |
| `vc-ring-odd` | ring.png @100 mm | inverted ring traced from a bitmap (curved medial axis) |
| `vc-ring-odd-ball6` | ring.png | same with a ball nose |
| `vc-wide-circle-error` | wide-circle.svg | 40 mm hole: "cannot execute V-Carve" |
| `vc-slot-odd-error` | slot.svg | inverted: 100 mm frame too wide |
| `line-square-f1000` | square.svg @100 mm | line V-carve, estimate 00:00:27 |
| `line-square-f100` | square.svg | line V-carve at F100, estimate 00:04:03 |
| `line-slot-d15-res05` | slot.svg | two loops, depth 1.5, resolution 0.5 |
| `relief-grad-intaglio` | gradient.png @40 mm | relief, intaglio, 0° passes |
| `relief-grad-emboss` | gradient.png | relief mode (white deep) |
| `relief-grad-90` | gradient.png | 90° passes |
| `relief-grad-45` | gradient.png | 45° diagonal passes |
| `relief-grad-stepover05` | gradient.png | stepover 0.5, resolution 0.5 |
| `relief-grad-stepover-reset` | gradient.png | 1 mm bit: stepover 1.8 reset to 0.3, depth limited to 0.5 |
| `relief-ring-ball6` | ring.png @60 mm | ball-nose drop-cutter compensation |
| `relief-ring-vbit` | ring.png @60 mm | V-bit relief (no compensation) |

## What `tests/parity.rs` compares, and the tolerances

All comparisons are on **parsed G-code** (a small reader in the test), never on text.

Every case: same header (`; CNC V6.4 …`, `G21`, `G90`, `G0 X0 Y0 F2000`) and footer
(`G0 Z1.000`, `G0 X0 Y0`), the same set of `F` values, no rapid XY move below safe Z, no Z below
`−depth`. The page's own strokes run through our time estimate give the time the page showed
(within 1 s; the page used unrounded points).

| Kind | Comparison | Tolerance |
|---|---|---|
| Line V-carve | every move, in order (kind, X, Y, Z); estimate string equal | 0.0015 mm (both write 3 decimals) |
| Medial-axis V-carve | every move, in order; estimate string equal. Also, as a check that does not depend on move order: deepest Z, cut bounds, two-way distance between the cut polylines sampled every 0.05 mm, depth at the same place, total cut length | moves 0.0015 mm; deepest Z 0.01 mm; bounds, XY and depth fields 0.06 mm; length 2 % |
| Refused (too wide) | we return `Err(VCarveError::TooWide)` with the page's message | – |
| Relief | the same passes between rapids, in the same order and direction (start/end points); every point of either toolpath lies on the other at the same depth, except segments touching the bottom row or right column (see difference 1); those edge samples must read the image's last row/column | XY 0.0015 mm, Z 0.01 mm (our grey values are whole numbers, the page used the float 0.299 R + 0.587 G + 0.114 B: half a level is 0.006 mm at 3 mm depth); estimate within 10 % + 1 s (difference 1 changes plunge and retract heights) |

Measured on the current captures: medial-axis and line cases are identical move for move (the
only text differences are `-0.000` vs `0.000` and the final newline); relief depth differences
are 0.0000 mm away from the edges.

**Why the medial axis may differ in move order in future cases.** The page triangulates with its
own Bowyer-Watson; we use `spade`. The Delaunay triangulation of points in general position is
unique and both add the same deterministic 1e-6 mm jitter, so the medial-axis geometry is the
same. Only the numbering of triangles differs. That numbering decides tie-breaks when chains are
joined into strokes at junctions (`startOrder` sorts by degree and radius, ties by node number)
and therefore which way a stroke runs and which points `cleanPath` thins out. All captured cases
still come out identical; if a new case does not, the field comparison above (0.06 mm) is the
stated fallback and the exact-move check can be dropped for that case.

## Intentional differences

Each is asserted in `tests/parity.rs::intentional_differences`, the robustness tests or a unit
test, as noted.

1. **Relief edge bug fixed.** The page samples pixel row `floor((mmH − 0)/mmH · imgH) = imgH` on
   the bottom pass and column `imgW` on the right edge: one past the image, so it reads white.
   Intaglio leaves the bottom pass at Z0 even over black; relief mode cuts it to full depth
   regardless of the image (TEST_REPORT.md, `vc.spec.js:819`). beltcam reads the last row/column
   for points on the edge of the image area; points outside it still read white, as before.
   Shown by every relief case (the parity test checks our edge samples against the image and that
   the page's were all "white") and `intentional_differences` (bottom-left of the gradient: page
   Z0, ours below −2.9).
2. **Feed 0 or negative is an error.** The page writes `F0` / `F-5` into the file (only the live
   estimate ignores it). beltcam returns `VCarveError::BadFeed`; also for the plunge feed and
   NaN. (`intentional_differences`, `robustness.rs::edge_settings`.)
3. **Safe Z and plunge feed are settings** (`safe_z`, default 1.0; `plunge_feed`, default 300). The
   page hard-codes `SAFE_Z = "1.000"` (`vc.html:533`) and F300. (`intentional_differences`.)
4. **V-bit depth limit is the exact cone depth** `d / (2 tan(a/2))`. The page rounds it to 0.01 mm
   (`parseFloat(maxDepth.toFixed(2))`), which for 60° gives 5.20 mm, 0.004 mm deeper than the cone.
   An info diagnostic `vcarve.depth.limited_by_tool` reports the reduction.
5. **Open paths.** The page closes every outline of 3+ points (`vc.html:1358-1360`), so line V-carve
   burns the closing chord of an open polyline. beltcam's line V-carve follows open paths as they
   are; medial-axis V-carve leaves open paths out with the warning `vcarve.open_paths_ignored`
   (they have no inside). (`intentional_differences`, `vcarve::tests::inverted_and_line_modes`.)
6. **Coordinates are used as given.** The page centres the whole drawing on the table centre and
   applies its "group size" scale. beltcam takes paths in work coordinates and does not move
   them; placement belongs to `Placement` in core. The parity test feeds the page's centred,
   scaled outlines (`reference-paths.json`).
7. **Flat-bottom option (new).** With `flat_bottom: true`, areas wider than the bit reaches are
   carved with the depth held at `−depth` instead of refusing the job, and the warning
   `vcarve.flat_bottom` reports the widest area, the reach, an estimate of the material left uncut
   (grid-sampled, mm²) and its bounds. Default `false` keeps the page's refusal.
   (`intentional_differences`: 40 mm disc ≈ π(20² − 3²) = 1228 mm²;
   `vcarve::tests::too_wide_and_flat_bottom`.)
8. **Flat end mill (new tool kind).** The page offers only V-bit and ball nose. A flat end mill
   cuts at full depth along the medial axis only where the area is at least as wide as the tool
   (elsewhere it would cut outside the outline; warning `vcarve.flat.narrow_skipped`). In relief it
   gets the same drop-cutter neighbourhood as a ball nose, with a flat bottom.
   (`vcarve::tests::flat_tool_never_cuts_outside`.)
9. **The too-wide check looks at every area.** The page stops at the first offending shape; beltcam
   checks all and reports the widest one (half-width, reach and position in the error). Same
   outcome: no program.
10. **No fallback to the 1.x algorithm.** The page falls back to `computeNestedVCarveLegacy`
    (`vc.html:2203`) when its own triangulator throws on degenerate input. `spade` handles those
    inputs (duplicates, collinear points), so the fallback is not ported; a triangulation failure
    would be `VCarveError::Triangulation`.
11. **Boundary distance with an R-tree.** The page finds the distance to the outline by searching
    a uniform grid ring by ring (`vc.html:3032-3075`); for points far from the outline in large
    drawings that takes minutes (a 2 km square). beltcam uses an R-tree with the page's
    point-to-segment formula: same values, O(log n). (`robustness.rs::huge_drawing_finishes`, ignored in debug builds; run with `cargo test --release -p beltcam-vcarve -- --ignored`.)
12. **Limits instead of hangs.** Relief refuses jobs above 2·10⁹ samples × tool-neighbourhood
    points (`VCarveError::TooLarge`); coordinates beyond ±1e9 mm are refused
    (`VCarveError::OutOfRange`). The page would freeze the tab.
13. **Settings the page silently replaces are reported.** Resolution 0 or invalid → 0.2, below
    0.05 → 0.05 (warning `vcarve.resolution.adjusted`); relief stepover outside 0.10..0.9 × d → 0.3 ×
    d (warning `relief.stepover.adjusted`). The values used are the page's.
14. **Text formatting only:** `0.000` instead of `-0.000`, and the file ends with a newline.
15. **Input image is grey.** `relief` takes an `image::GrayImage`. The page converts canvas RGBA
    with 0.299 R + 0.587 G + 0.114 B (BT.601) and keeps the fraction; for the same depths the
    importer must use those weights (the `image` crate's own `to_luma8` uses BT.709 weights) and
    composite alpha on white.

## Not ported

- The legacy 1.x V-carve engine (see 10).
- File import, thresholding and contour tracing (`parseBitmap`, `parseSVG`, `parseDXF`): these
  belong to `beltcam-import`.
- UI-only behaviour: part list, selection, preview, language switch, message box.
