# beltcam-cut: parity with GORDIX Studio's Cut Converter

Original: `~/Documents/gordix-studio-offline/CNC.html` (MIT, © GORDIX || cubiio).
Reference programs: `tests/golden/<case>/`, captured from the page with `tools/golden/cut.js`
(25 cases). The test is `tests/parity.rs`. It compares parsed toolpaths:

- Cutting moves must match within **0.01 mm**, both ways, at the same Z and feed. For the
  laser, the moves made with the laser on are compared.
- Travel destinations (`G0 X Y`) must come in the same order, within **0.05 mm**.
  clipper2 places arc vertices slightly differently from clipper.js, so the start point of
  an offset loop can move by up to one arc step, about 0.025 mm.
- Tab positions must match within **0.1 mm**.
- Header, footer, tab warning texts and nesting depths must be identical.
- The time estimate must show the page's `HH:MM:SS`, within 1 s.

Cases marked "Same" below match on all of these checks. For every intentional difference,
the test asserts the new behaviour.

| Case | Result |
|---|---|
| laser-rect, laser-shapes, outer-rect, outer-uneven-passes, shapes-inner-outer, shapes-laser-inner-outer, nested-outer, nested-mixed, resolution-coarse | Same (beyond the laser Z fix, §4) |
| pocket-rect, pocket-rect-overlap, pocket-island-cw, shapes-group-settings | Same cuts. beltcam retracts where the page stays down (§3) |
| pocket-island-ccw, pocket-shapes | Islands are kept (§1) |
| tabs-rect, tabs-wide-clamped, tabs-short-rect, tabs-long-rect, tabs-high, tabs-small-holes, tabs-rounded | Same cuts except on tab spans. Tabs move off curves (§9) |
| open-laser, open-outer | Open paths stay open (§6) |
| vertical-line-laser | The page made no cut. beltcam cuts the line (§7) |

## Intentional differences

### 1. Pocket islands are decided by containment, not winding
- **Page** (`CNC.html:1998-2045`): unions the selected outlines with the NonZero rule. An
  island wound the same way as its frame merges into the frame, and the scan lines mill
  straight through it. This is common in practice, because DXF circles are always
  counter-clockwise. TEST_REPORT: `cnc.spec.js:715`.
- **beltcam**: outlines inside an odd number of the group's other outlines are islands.
  Windings are normalised (outer CCW, island CW) and the union uses the Positive rule.
- **Why**: milling away an island ruins the part.
- **Tests**: golden `pocket-island-ccw` and `pocket-shapes` (`check_islands`: the page cuts
  into the island, beltcam keeps the tool radius clear of it); `pocket::tests::island_kept_whatever_the_winding`.

### 2. The pocket contour is one offset of the whole region
- **Page**: offsets each island by +r and the frame by −r separately. An island closer than
  2r to the wall gets a contour loop that cuts into the wall.
- **beltcam**: offsets the frame and its islands together by −r, so loops merge where they
  meet and never leave the pocket. The loops come out in the same order (islands first,
  then the outline), counter-clockwise, as on the page. When the loops do not touch, the
  result is identical to the page's.
- **Tests**: `pocket::tests::island_near_wall_contour_stays_in_pocket`; all pocket goldens.

### 3. Linking: retract between different paths
- **Page** (`CNC.html:2514-2520`): when the next path starts within 1.5 × tool diameter of
  where the last one ended, the tool feeds there at depth. The link can run through uncut
  material, the wall between two pockets, or an island (`pocket-island-cw` has such a
  diagonal link at full depth beside the island).
- **beltcam**: retracts to safe Z between different paths by default. With
  `CutJob::stay_down_links = true`, the tool stays down only inside a pocket, only for
  links of at most 2 × tool diameter, and only when every point of the straight link meets
  both conditions:
  - it lies inside the pocket's working area (the region shrunk by r, with 0.01 mm slack);
  - it lies within r (+0.001 mm) of a segment this pocket has already cut at the same depth
    or deeper.

  The test is on the tool centre, so a 50 % overlap zig-zag stays down again, while a link
  across an island or a wall always retracts. Profile cuts (outside, inside) and the laser
  always retract.

  Kept from the page: on the next depth pass of the same loop, when the start point is
  within 0.5 mm of where the tool is, the tool plunges in its own slot without retracting.
- **Why**: feeding through material at full depth breaks bits and gouges the part, and the
  belt drive is easily pulled off line.
- **Cost**: more retracts in pockets. `pocket-rect` takes 57 s instead of 47 s.
- **Tests**: Links goldens (the only page cuts beltcam leaves out are links of at most
  1.5 × D; the page's travels are a subsequence of ours);
  `pocket_stay_down_links_inside_cleared_area` (with the option on, `pocket-rect` matches
  the page exactly); `stay_down_links_never_cross_islands`;
  `tests::pocket_retracts_between_paths_by_default`; `tests::stay_down_never_links_two_separate_pocket_regions`.

### 4. Laser: no Z while the laser is on
- **Page**: tracks Z from the milling safe height (2 mm), so the first laser move is
  `G1 X.. Y.. Z0.000` with the laser on. The first edge is burned while Z moves.
- **beltcam**: moves to `CutJob::laser_z` (default `Some(0.0)`, i.e. Z0 like the page) with
  `G0` **before** the first `M03`, then never moves Z with the laser on. `laser_z: None`
  writes no Z for laser parts at all.
- **Tests**: `check_common` (all goldens: no Z change with the laser on);
  `tests::laser_reaches_z_before_m03_and_never_moves_z_while_on`.

### 5. Laser: always off between paths
- **Page**: the stay-down rule from §3 also applies to the laser. It uses the router's
  diameter field, default 6.35, so the threshold is 9.5 mm. The page writes `M03 S255` and
  then a `G1` to the next start, which burns the link.
- **beltcam**: `M05`, `G0` to the next start, `M03`.
- **Test**: `tests::laser_switches_off_between_close_paths`.

### 6. Open paths stay open
- **Page** (`CNC.html:1433-1435`): closes every path of 3+ points. An open polyline gets its
  chord burned or offset as if it were closed. A 2-point line is traced there and back.
- **beltcam**: a path is closed when the drawing says so, or when its ends are within
  0.01 mm. A closed path with no area counts as open.
  - Laser follows an open path once.
  - Outside and inside cut an open path along its centre line, with the warning
    `cut.open_path.centre_line`.
  - Pocket skips an open path, with the warning `cut.pocket.open_path`.
  - Open paths never contain other parts.
- **Tests**: golden `open-laser` and `open-outer` (`check_open`: the open path is cut exactly,
  its chord is not, and everything away from it matches the page);
  `tests::open_paths_are_not_pocketed`; `part::tests::closed_detection_and_degenerate_paths`.

### 7. Zero-width drawings work
- **Page**: scales the drawing to "Total Width" by dividing by its width. A vertical line
  gives NaN coordinates (TEST_REPORT `cnc.spec.js:289`), and the downloaded program has no
  cut.
- **beltcam**: takes a drawing already placed at true size, with no rescale (`Placement`
  in beltcam-core handles that), so the line is cut.
- **Tests**: `vertical_line_is_cut`; `tests::zero_width_drawing_is_cut_along_the_line`.

### 8. Invalid settings are rejected up front
- **Page**: step-down 0 loops forever (`cnc.spec.js:848`). An empty feed writes `FNaN`
  (`cnc.spec.js:827`). An empty width drops the toolpath.
- **beltcam**: `generate` returns `CutError::InvalidSetting` for any of these that is not a
  finite number or is ≤ 0:
  - feed, plunge feed
  - tool diameter, depth, step-down (milling)
  - laser power outside 0..=`laser_s_max`
  - safe Z, `laser_s_max` and `laser_z` (`CutError::InvalidJob`)

  It returns `CutError::TooManyPasses` when depth / step-down needs more than 1000 passes,
  `CutError::BadGeometry` for coordinates that are not finite or are over 1e6 mm, and
  `CutError::NothingToCut` when nothing produces a toolpath.

  The page's clamps are kept: overlap 0.1–0.9, resolution ≥ 0.1, tab width 3–8, tab
  height 2–6. The "width" field does not exist in beltcam; see §7.
- **Tests**: `job::tests::*`; `tests::step_down_zero_or_nan_is_an_error_not_a_hang`;
  `tests::empty_feed_or_tool_is_an_error`; `tests::bad_geometry_is_rejected`; the
  proptest `prop::never_panics_or_goes_too_deep`.

### 9. Tabs keep off tight curves when there is room
- **Page** (`CNC.html:511-533`): avoids only sharp corners, meaning more than 35° of turn
  between the chords 1 mm before and after a point. Outside offsets round every corner to
  the tool radius, and a 3.175 mm radius turns only about 18° there. As a result, the page
  often puts a tab half on a rounded corner (`tabs-rect`, `tabs-high`, `tabs-rounded`).
- **beltcam**: also treats as corners the points where the path curves tighter than a
  10 mm radius (`tabs::MIN_TAB_RADIUS`). The search is the page's: same window, same score,
  up to 10 mm clearance. When no spot in the window is clear of curves (small holes,
  discs), it falls back to the page's corner list, so those tabs stay exactly where the
  page put them.
- **Tests**: tab goldens (`check_tabs`):
  - cuts are the same except on the tab spans of either program;
  - tab counts are equal;
  - every moved tab lies on a straight stretch;
  - tabs on the d10/d8 holes and the disc are unchanged.

  Also `tabs::tests::tabs_avoid_tight_curves_when_there_is_room`.

### 10. Problems are reported
- **New warnings**:
  - `cut.offset.empty`: the tool does not fit inside the outline.
  - `cut.pocket.empty`: the tool does not fit inside the pocket.
  - `cut.feed.above_machine_max`: feed above F2000.
  - `cut.depth.above_machine_max`: depth over 30 mm.
- **Page**: drops these parts silently.
- **Tab warnings**: `cut.tab.short`, `.reduced`, `.gap`, `.near`, `.ratio` and `.too_high`
  have the page's English text and the values as arguments. The page shows them in a
  `confirm()` dialog.
- **Tests**: `check_common` (tab warnings equal the page's in every golden);
  `tests::tab_warnings_are_diagnostics`; `tests::tool_too_big_is_reported`;
  `tests::feed_and_depth_above_machine_limits_warn`.

### 11. Smaller differences
- **Zero-length moves are not written.** The page repeats the last point of laser loops
  and writes a zero-length `G1` at the start of each depth pass. The geometry is
  unchanged, and the modal `F` moves to the next line.
- **Pocket groups.** The page pockets together the parts selected when "Mill Pocket" is
  applied. beltcam pockets together the parts with the same `PartJob::pocket_group` and
  identical settings. As on the page, the group's first part supplies the nesting depth
  used for ordering.
- **Multi-loop offsets.** When an offset splits into several loops (e.g. a narrow waist),
  loop order follows clipper2 and may differ from clipper.js. No golden case covers this.
- **Configurable values.**
  - `CutJob::safe_z`: default 2, like the page's fixed `SAFE_Z`.
  - `CutSettings::laser_power`: default 255; the page hard-codes S255.
  - `CutSettings::plunge_feed`: default 300; the page hard-codes F300 for plunges and tab
    ends.
- **Time estimate.** `estimate_like_original` uses the page's model (`CNC.html:2231-2389`).
  The number differs only where the program differs, e.g. pockets with retracts (§3).
- **Tool radius rounding.** Offsets use clipper2-rust with the page's settings: scale
  10 000, arc tolerance 0.25 units, miter limit 2, round joins. Loops are rotated to start
  where clipper.js starts them: counter-clockwise, at the vertex after the lowest one
  (rightmost of the lowest).

## Not ported (not toolpath logic)
- DXF/SVG/bitmap import, "Total Width" rescale and group resize. These belong to
  beltcam-import and `Placement`.
- The 3D preview, the part list UI, and translations: diagnostics carry codes and
  arguments, and the UI translates them.
