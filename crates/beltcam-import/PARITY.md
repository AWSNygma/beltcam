# beltcam-import: parity with GORDIX Studio

The reference is what the original pages hold right after loading a file, captured by
`tools/golden/import.js` into `tests/golden/<case>/` and compared in `tests/parity.rs`:

| Reference | Cases | How it is compared |
|---|---|---|
| `GordixDXF.parse` (dxf-curves.js, used by all three pages) | `dxf-*` (7) | path by path in order: same point count, points within 1e-6 mm (measured: ≤ 3e-14 mm), same `closed` flag and layer |
| CNC.html `parts[].rawPath` (Smoothness 0.01) | `cnc-*` (9) | shapes after one uniform scale + offset; that scale is then checked against the file's true size |
| draw.html `rawSvgPaths` | `draw-*` (5) | same, Y flipped |
| vc.html `parts[].rawPath` (Smoothness 0.01) | `vc-*` (2) | same, order-independent (vc.html sorts by area) |
| draw.html `finalContours` (default settings) | `raster-*` (5) | outline by outline in pixels: same point count, points within 0.002 px (measured: ≤ 1.4e-14 px) |

Shape comparisons measure how far every reference point lies from our path (≤ 0.02 mm in
all SVG cases, ≤ 0.01 mm in the DXF ones) and how far our points lie from the reference path
(≤ 0.02 mm against CNC.html and vc.html, ≤ 0.2 mm against draw.html, whose arc-length
sampling cuts corners, ≤ 0.26 mm against draw.html's 0.01-inch chords).

Every difference below is deliberate. The tests named in the last column assert beltcam's
behaviour.

## Size and units

| Original | beltcam | Why | Test |
|---|---|---|---|
| CNC.html and vc.html scale every drawing to "Total Width" (default 100 mm) and centre it (CNC.html:1367-1390, vc.html:1317-1335). A 40 × 30 mm DXF comes out 100 × 75 mm. | Drawings keep the size the file declares, in the file's own coordinates. Centring and rescaling are `Placement`'s job. | Principle 2 (true size). A silent 2.5× rescale ruins parts. | `cnc_pocket_dxf_true_size` |
| draw.html never reads `$INSUNITS`: it looks for `70` two lines after `$INSUNITS` instead of one (draw.html:1048-1061). An inch drawing comes out 25.4× too small. dxf-curves.js reads the value but no page uses it. | `$INSUNITS` sets the scale: 1 in, 2 ft, 4 mm, 5 cm, 6 m, plus miles, km, µin, mils, yards, Å, nm, µm, dm, dam, hm, Gm (`import.dxf.units_other`). | Correct size. | `draw_shapes_inch_dxf_honours_insunits`, `dxf_shapes_inch`, `dxf::tests::insunits` |
| A DXF without `$INSUNITS` (or 0) is silently mm. | Read as `DxfOptions::assume_units` (mm) with an `import.dxf.units_assumed` warning; `source_units` is `None`. `force_units` overrides a wrong header. | Principle 2: unknown units are reported, never guessed silently. | `dxf_unitless` |
| SVGs smaller than their page are stretched to the page width: CNC.html and draw.html put the page width into Total/Output Width and then scale the drawing's bounding box to it (CNC.html:930-941 + 1367; draw.html:1124-1165). A 30 × 20 mm rectangle on a 100 mm page comes out 100 × 66.7 mm. | Physical size from the root `width`/`height` units and the `viewBox`. The page's bottom-left corner is the origin, so the drawing also keeps its place on the page. | True size. | `cnc_margin_svg_keeps_true_size`, `draw_small_on_page_keeps_true_size`, `svg::tests::small_drawing_keeps_its_size_and_place_on_the_page` |
| CNC.html treats `pt` as px (any unknown suffix falls through to 25.4/96), so `width="144pt"` is 38.1 mm. | 144 pt = 2 in = 50.8 mm (`em`/`ex`/`pc` are converted as browsers do, with `import.svg.units_other`). | Correct size. | `cnc_units_pt`, `svg::tests::physical_size_from_units` |
| vc.html divides the mm width by the content's bounding box and then applies the CTM, which already contains the viewBox scale (vc.html:1166-1177): an 80 mm rectangle in a mm + viewBox file comes out 377.94 mm. | 80 mm. | Correct size. | `vc_mm_svg_keeps_true_size` |
| A percentage `width` is skipped and the viewBox used at 96 dpi, silently. | Same size, with an `import.svg.percent_size` warning. No width/height at all: viewBox at 96 dpi with `import.svg.no_size`. Unitless/px sizes get an `import.svg.px_units` info. | Principle 6 (report, don't hide). | `cnc_units_percent_uses_viewbox`, `cnc_units_viewbox_only`, `cnc_units_none_is_px_at_96_dpi` |
| draw.html converts px with 0.264583 mm/px (378 px → 100.0 mm). | 25.4/96 exactly (378 px → 100.0125 mm). | Exact CSS px. | `draw_viewbox_only` |

## Open and closed paths

| Original | beltcam | Why | Test |
|---|---|---|---|
| CNC.html and vc.html close every path with more than two points by repeating its first point (CNC.html:1433-1435, vc.html:1358-1360); draw.html drops dxf-curves.js's `closed` flag and treats every SVG/DXF path as closed (draw.html:1012, 2201-2206). Open lines are burned twice, arcs get their chord. | `Path::closed` is the entity's own flag: DXF `LINE`, `ARC`, open `LWPOLYLINE`/`POLYLINE`, open `SPLINE`, partial `ELLIPSE`; SVG `<line>`, `<polyline>` and subpaths without `Z` stay open. Closed paths do not repeat their first point. | Correct output; the GORDIX Studio tests mark this as a bug (draw.spec.js:701, 778). | `dxf_shapes`, `cnc_shapes_svg`, `draw_shapes_svg`, `draw_features_svg` |
| — | An open path whose two ends are within 1e-6 mm of each other is reported closed (e.g. an `ARC` from 0° to 360°, a polyline drawn back to its start without the closed flag). | It is closed geometrically, and generators need closed loops for inside/outside/pocket cuts. | `util::tests::finish_path_rules` |
| Consecutive identical points are kept. | Points closer than 1e-9 mm to the previous one are merged. | Zero-length segments break offsetting and tab placement. | `util::tests::finish_path_rules` |

## SVG shapes, layers and colours

| Original | beltcam | Why | Test |
|---|---|---|---|
| `rx`/`ry` on `<rect>` are ignored in all three pages (CNC.html:1310, draw.html:1356, vc.html:1258): rounded rectangles come out with sharp corners. | Rounded corners (usvg). | Correct geometry. | `draw_features_svg` (reference path 0 skipped and checked separately), `svg::tests::rounded_rect_open_closed_and_winding` |
| CNC.html also imports the template shapes inside `<defs>` and ignores `<use>` (CNC.html:1259); draw.html and vc.html expand `<use>` by hand. | usvg resolves `<use>`, `<symbol>`, nested `<svg>`, CSS and `transform` the way browsers render them; `<defs>` content is not drawn by itself. | Correct geometry. | `draw_shapes_svg`, `draw_features_svg`, `svg::tests::transforms_use_and_layers` |
| Curves are sampled: CNC.html every 0.5 user units then Douglas-Peucker at Smoothness 0.1; draw.html every 0.2–1 user units along the arc length (cuts corners); vc.html `len / 0.5` samples; circles and ellipses are 64-gons. | Curves are flattened to `SvgOptions::tolerance` (0.01 mm) with corners kept exactly. The importer does not simplify: Smoothness belongs to the generators. usvg first turns arcs, circles and ellipses into cubic Béziers (radial error ≤ 0.027 % of the radius, 0.027 mm at r = 100 mm). | Accuracy independent of drawing size. | `svg::tests::curve_tolerance`, every SVG parity case |
| Layer = `inkscape:label` / `id` / `class` of the nearest `<g>`, else `"Default"` (CNC.html:1261-1271); draw.html and vc.html have no layers. | Nearest enclosing Inkscape layer (`inkscape:groupmode="layer"`) first, then the nearest `<g>` with a label or id, else `""`. Groups inside `<defs>` are templates, not layers. `class` is not used. | Inkscape files put auto-named groups (`g123`) inside layers; the layer is what users mean. | `cnc_shapes_svg`, `draw_features_svg` |
| No colours. | `DrawingPath::color` = stroke colour, else fill colour (plain colours only). | Lets the UI group paths by colour. | `draw_features_svg` |
| `<text>` and `<image>` are silently ignored. | Ignored with `import.svg.text_ignored` / `import.svg.image_ignored` warnings. Nothing is loaded from disk or the network. | Principle 6; library purity. | `svg::tests::empty_text_and_missing_namespace` |
| — | A root `<svg>` without `xmlns` gets the SVG namespace added before parsing, so it imports instead of failing. | Hand-written files. | same test |
| Broken or truncated SVG gives no paths and the page keeps the previous file's parts (cnc:266, vc:803). | `Err(ImportError::Svg)`; `.svgz` is reported as unsupported. | Principle 6. | `svg::tests::invalid_documents_are_errors`, `robustness.rs` |

## DXF

| Original | beltcam | Why | Test |
|---|---|---|---|
| Curve tolerance 0.01 *drawing units* in the entity's own (block) coordinates: an inch file gets 0.254 mm chords, a block inserted at scale 0.5 gets 0.005 mm ones. SPLINE samples: one per 0.5 drawing units of control polygon. | `DxfOptions::tolerance` (0.01 mm) applies to the final drawing in mm: the entity's tolerance is divided by the insert chain's largest scale factor. SPLINE samples: one per 0.5 mm. Same formulas otherwise, so mm files without scaled inserts give identical points. | Accuracy in mm, whatever the units. | `dxf_shapes_inch` (run at 0.254 mm it matches point for point; path 5 = spline), `dxf_blocks` (paths 3 and 8) |
| Entities on layer `0` inside a block keep layer `0`. | They take the `INSERT`'s layer (DXF convention), as do `BYBLOCK` colours. | That is how CAD programs show them. | `dxf_blocks`, `dxf::tests::insert_scale_rotation_array_and_inheritance` |
| No colours. | `62` (ACI, through the standard palette), `420` (true colour), `BYLAYER` from the `LAYER` table (a negative "layer off" colour gives its absolute value), `BYBLOCK` from the `INSERT`. | UI grouping. | `dxf_blocks`, `dxf::tests::paper_space_unsupported_and_colors` |
| `ELLIPSE` with extrusion (0, 0, −1) is drawn with the minor axis on the wrong side, so a mirrored partial ellipse bulges the wrong way. (`LINE`, `SPLINE` and `ELLIPSE` are in world coordinates; the X mirroring of `LWPOLYLINE`, `POLYLINE`, `CIRCLE`, `ARC` and `INSERT` is kept.) | Minor axis = extrusion × major axis. | Correct geometry. | `dxf_blocks` (reference path 25 skipped and checked separately), `dxf::tests::mirrored_partial_ellipse_uses_flipped_minor_axis` |
| A huge `ARC` angle (e.g. −1e300) makes `while (sweep <= 0) sweep += TAU` (dxf-curves.js:69, 208) spin forever. A block inserting itself recurses to depth 16 with exponential fan-out; `INSERT` arrays have no limit. NaN numbers become NaN coordinates. | Sweep is reduced with `rem_euclid`. Self-inserting blocks are skipped (`import.dxf.recursive_block`), depth stays at 16 (`import.dxf.nesting_too_deep`), one array is capped at 100 000 copies, a file at 1 000 000 block expansions and 20 000 000 points (`import.too_large`). Paths with non-finite coordinates are dropped (`import.dxf.bad_number`). | No input may hang or produce NaN. | `dxf::tests::bad_numbers_do_not_hang_or_panic`, `nested_and_recursive_blocks`, `exponential_blocks_are_bounded`, `robustness.rs` |
| Unsupported entities (`TEXT`, `MTEXT`, `HATCH`, `DIMENSION`, `POINT`, meshes, ...) and `INSERT`s of missing blocks are silently ignored. | Same geometry, with `import.dxf.unsupported_entity` (type and count) and `import.dxf.missing_block` warnings. A SPLINE whose knots do not fit falls back to the original's Catmull-Rom curve with `import.dxf.spline_fallback`. | Principle 6. | `dxf_blocks` |
| Garbage text gives an empty drawing; binary DXF is read as garbage. | `Err(ImportError::NotDxf)` / `Err(ImportError::BinaryDxf)`. A valid DXF without geometry is `Ok` with an `import.empty` warning. | Principle 6. | `dxf::tests::garbage_and_binary_are_errors_empty_is_ok` |
| Text is read as UTF-8 by `FileReader.readAsText`. | UTF-8 when valid, else Latin-1 (close to the Windows code pages of older DXF files). | Layer names in old files. | — |

## Bitmap tracing

`raster::trace` is draw.html's tracer (`buildInkField`, `traceMarchingSquares`,
`refineContour`, `finalizeContour`; draw.html:1615-1838) ported line for line and run at its
default settings, it reproduces draw.html's outlines to 1e-14 px. CNC.html and vc.html used a
Moore-neighbour trace of pixel centres plus Laplacian smoothing (CNC.html:346-360, 1041-1079;
vc.html:628-660, 927-1000). That trace is not ported: it puts outlines through pixel centres,
half a pixel inside the ink, rounds corners, and ignores the image's outer pixel row and
column, so it cannot trace ink that touches the image edge. draw.html's "single line"
(centreline) mode belongs to `beltcam-draw`.

| draw.html | beltcam | Why | Test |
|---|---|---|---|
| Noise filter: outlines with a perimeter ≤ the noise slider (10 px) are dropped. | `TraceOptions::min_area_px` (8 px², which also drops a 2 × 2 speck): the area enclosed, not the perimeter. | A thin long hairline has a large perimeter but no area. | `raster_speck_is_noise`, `raster::tests::ring_has_hole_cw_and_noise_filter` |
| Grey level as a float from the browser's decoder. | Grey level rounded to 0..255 (`image::GrayImage`), after the same alpha compositing on white. Anti-aliased JPEG edges can move by a few thousandths of a pixel, and the `image` crate's JPEG decoder is not Chrome's. | One greyscale type shared with relief carving. | `raster::tests::load_composites_alpha_and_rejects_garbage` |
| Simplification `max(0.08 px, 2 % of the segment-length slider)`, 0.35 px without smoothing. | `simplify_px: None` gives the same rule with the slider at its default (1 mm): `max(0.08 px, 0.02 mm)`, 0.35 px without smoothing; `Some(px)` sets it. | The segment-length slider is a G-code option, not a trace option. | raster parity cases |
| Canvas pixels, Y down, outer outlines clockwise on screen. | mm with Y up, image bottom-left at the origin, outer outlines counter-clockwise and holes clockwise. | beltcam's coordinate convention. | `raster_ring_outer_ccw_hole_cw` |
| A corrupt image leaves "Processing..." forever (draw.spec.js:827). | `Err(ImportError::Image)`. Images over 16 384 px a side or 64 Mpx are refused. | Principle 6; bounded memory. | `raster::tests::load_composites_alpha_and_rejects_garbage`, `robustness.rs` |
