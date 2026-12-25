# beltcam-draw: parity with GORDIX Studio's Draw Converter

Reference: `~/Documents/gordix-studio-offline/draw.html` (MIT, © GORDIX || cubiio).
Golden cases: `tests/golden/<case>/`, captured by `tools/golden/draw.js` (Playwright driving
the original page in Google Chrome). The test is `tests/parity.rs`.

## How parity is checked

`tests/parity.rs` runs all 25 golden cases through beltcam with travel optimisation **off**.
It compares parsed toolpaths, not text. It checks:

- the same header lines, feed and footer (`G0 X0 Y0`);
- the same strokes in the same order;
- every move within 0.01 mm, with the same `M03 S` and per-move `S`;
- the same contour and fill-line counts as the page's stats.

The SVG-export cases compare the `<svg>` element exactly, every `<path>`/`<line>` coordinate
within 0.01 mm, and every opacity string exactly. The download file name is checked for every
case.

Result at capture time: on all 21 bitmap and SVG-export cases the output is byte-identical to
the page's. The 4 vector cases differ only in the intentional differences below, and the test
asserts beltcam's behaviour for them.

Cases: square (PNG, transparent PNG), gray at threshold 128 and 200, speck with noise 10 and 0,
circle at smoothing 0, smoothing 6 / resolution 0.5, and resolution 5, hatch fill at 0°, 45°
(spacing 2), 90° (spacing 0.5) and 135° (spacing 1.5), a ring with its hole toggled off,
grayscale hatch S10–S200, single-line at width limit 12 and 100 and at smoothing 0, pen
10 mm + width 200 + feed 900, SVG shapes with and without 45° fill, DXF shapes at resolution 1
and 3, and SVG export of a hatch and of a grayscale hatch.

## Intentional differences

| # | GORDIX Studio | beltcam | Why | Test |
|---|---|---|---|---|
| 1 | Every SVG/DXF path is closed. `generateGcode` adds a move back to the start and the SVG adds `Z`, so a `<line>` is burned twice and an arc gets its chord (TEST_REPORT, draw.spec.js:701, 778). | Open paths stay open: no closing move and no `Z`. | Bug. | parity: `svg-shapes`, `svg-shapes-fill-45`, `dxf-shapes`, `dxf-shapes-res-3` (`check_vector_open_paths`); unit `open_paths_stay_open` |
| 2 | Hatch treats every selected path as a polygon. An open "V" polyline became a triangle and took part in the even-odd fill; inside the frame it showed up as a hole. | Open paths have no inside and are never hatched. An info diagnostic `draw.fill.open_paths_not_filled` says so. | Follows from 1. | parity: `svg-shapes-fill-45` (`check_vector_hatch`: identical hatch away from the open paths); unit `hatch_respects_holes_spacing_and_fallback` |
| 3 | The fill selection is a set of contour indices. After re-tracing (threshold or noise change), the indices point at other shapes or at none, and new shapes are not filled (draw.spec.js:408). After "None", the next re-trace selects everything again (`processImage`, :2241-2250). | `FillSelection { filled_by_default, toggled: Vec<ShapeRef> }`. `ShapeRef::At(point)` flips the innermost closed shape under a point in input coordinates. `ShapeRef::Path(i)` flips the shape from input path *i*. Shapes that appear after a re-trace get the default, and "None" stays none. | Bug. | unit `fill_selection_is_stable_across_retracing`; parity `ring-fill-hole-toggled` |
| 4 | Empty input gives `-Infinity` bounds and a blank width field. A corrupt image hangs on "Processing…". | `Err(DrawError::NoInput / NothingToDraw / InvalidImage)`. Decoding errors belong to beltcam-import. | Bug. | unit `empty_input_is_an_error_not_infinity` |
| 5 | Output is always scaled to the "Output Width" field (100 mm for images; for SVG, the page width rather than the drawing's). | `DrawJob::width = None` (default) keeps true size: the image's `width_mm` or the paths' own size. `Some(w)` scales the job's extent to `w` mm. | Architecture principle 2. | unit `true_size_by_default_and_width_scales`, `image_true_size_and_placement`; parity passes the page's width explicitly |
| 6 | Paths are always ordered nearest-neighbour from X0 Y0. Open paths may be reversed; closed paths start at their first point. After a closed path, the search continues from its *last listed vertex*, not the start the tool returned to. | `TravelOptions::optimize` (default **on**) merges open paths whose ends are within 0.05 mm (vpype `linemerge`), lets closed paths start at the nearest vertex (`reloop`) and orders nearest-first with reversal (`linesort`). It reports pen-up travel before/after as info `draw.travel.optimized`. With `optimize: false`, the order is the original's exactly, including its position bookkeeping. | Pen-up travel dominates long plots (RESEARCH.md §4 item 18). | parity runs with it off; `travel_optimisation_keeps_the_drawing` (all cases: same drawn length, travel not longer); unit `travel_optimisation_reports_…`, `order::tests` |
| 7 | More than 200 000 scan lines: the fill silently disappears. | Same limit, plus warning `draw.fill.too_many_lines` with the estimate. | Report, don't hide. | unit `too_many_hatch_lines_is_a_warning` |
| 8 | Spacing ≤ 0.05 mm or empty: silently 1 mm. | Same fallback, plus warning `draw.fill.spacing_fallback`. | Report, don't hide. | unit `hatch_respects_holes_spacing_and_fallback` |
| 9 | Empty or 0 feed writes `G1 F` with the raw field text. Width ≤ 1 falls back to 100 mm (≤ 0 in `generateGcode`). | Feed ≤ 0 or not a number, width ≤ 0, resolution ≤ 0, or a non-finite angle gives `Err(InvalidOption)`. Feed is written by `nc::Writer` (`F1500`, or one decimal). | No invalid numbers in the file (principle 3). | unit `invalid_options_are_errors` |
| 10 | Vector resampling never goes finer than one canvas unit (1/1000 of the drawing width; 2.6 mm on a 2.6 m drawing). | The resolution is honoured down to 0.01 mm; finer values are raised to 0.01 mm with warning `draw.resolution.too_small`. The collinear-merge tolerance stays at the original's 0.02 canvas units. | The original limit was an artefact of its 1000-px preview canvas. | parity cases are unaffected (resolution ≥ 1 canvas unit) |
| 11 | Grayscale power reads raw R, G, B and ignores alpha, so transparent pixels count as black (full power). The ink field uses float luma. | `DrawImage` is 8-bit grey with alpha already composited on white, so transparent is white. Rounding luma to 8 bits moves anti-aliased edges by under 0.01 px. | Bug (burning transparent background). | parity `square-transparent` (identical) |
| 12 | `S max = 0` was read as 255 (`parseFloat(..) \|\| 255`). | The value is used as given. `s_min > s_max` inverts the mapping. | Bug. | – |
| 13 | Grayscale hatch on SVG/DXF input silently used full power (no pixels). | If `DrawInput::image` is given with vector paths, beltcam samples it at each move's midpoint (via the image placement). Without an image: full power plus info `draw.fill.grayscale_needs_image`. | New capability; report, don't hide. | unit `grayscale_on_vector_paths_samples_a_placed_image`, `grayscale_power_follows_grey_level` |
| 14 | Grayscale moves per hatch line were unbounded (a tiny resolution on a long line could freeze the tab). | At most 100 000 moves per line; longer moves above that, with info `draw.fill.grayscale_steps_capped`. Every loop has an iteration bound. | Never hang. | proptests `never_hang::*` |
| 15 | For closed vector paths the last sampled point (≈ the first) is written, and then the closing move to the first point is written again: a zero-length duplicate. | Written once. | Cosmetic. | parity ignores moves < 0.001 mm |
| 16 | The SVG export height for vector input uses the preview canvas height, truncated to a whole canvas unit. | Exact height. | Cosmetic (no fixture affected). | – |
| 17 | Pen diameter and single-line width limit are clamped by the form fields. | Clamped the same way (0–13 mm, 1–1000 px), with warnings `draw.pen.diameter_clamped` and `draw.single_line.width_clamped`. | The library has no form. | unit `pen_offset_and_clamp` |
| 18 | A source name that sanitises to nothing (e.g. `.png`) gives `_O.gcode`. | `output_O.gcode`. | Cosmetic. | unit `file_names` |
| 19 | – | `DrawJob::center_on_origin = false` keeps the input's coordinates instead of centring the job on X0 Y0 (default true, as in the original). | Lets the app place drawings on the table. | unit `true_size_by_default_and_width_scales` |

Numbers are written as the original writes them. They are rounded like JavaScript's
`toFixed(3)`, where exact ties go away from zero, unlike Rust's ties-to-even. The only change
is that `-0.000` is written as `0.000`.

## Not ported, and why

- Preview canvas, 5 cm grid, zoom/pan, layer toggles, theme, language tabs, dual-slider UI and
  click hit-testing (draw.html:545-995, 2111-2157, 2341-2382) belong to beltcam-app.
  `Plan::contours`, `Plan::hatch` and `Plan::output_to_input` give the app what it needs.
- SVG/DXF import (draw.html:997-1432) belongs to beltcam-import. The parity tests feed the
  page's own imported geometry (`reference-paths.json`). The import bugs (`$INSUNITS` ignored,
  SVG stretched to the page width) are fixed there.
- `traceContour` (draw.html:2024-2042) is dead code in the original.
- The image decoding and threshold preview (`renderBinary`, :1459-1475) belong to the app and
  beltcam-import. The threshold itself is applied here.
