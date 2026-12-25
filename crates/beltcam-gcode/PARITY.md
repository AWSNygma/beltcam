# beltcam-gcode: parity with GORDIX Studio

This crate ports the G-code Adjuster (`Gcodetrans.html`) and the Parameters Guide
(`params.html`). Reference output was captured from the original pages with
`tools/golden/gcode.js` into `tests/golden/`:

- 28 Adjuster cases (every option, combinations, arcs with I/J and R, an inch file, tabs on
  lines and arcs, a G91 file, a laser file, multi-pass parts). `tests/parity.rs` compares the
  motion of both files (G0/G1/G2/G3 sequence, end points and arc centres within 0.01 mm,
  feeds), the values the page detects on load, the tab warnings word for word, the metric
  notice, the bounds and the time estimate.
- The Parameters Guide calculator over 7 materials × 6 diameters × 4 flute counts × 3 cutter
  types (504 results), each material's default bit, the material reference table and the laser
  table in English, Chinese and Japanese. `tests/params_parity.rs` compares them all.

Everything matches except the differences below. Each is intentional, and the parity test
asserts beltcam's behaviour for it.

## G-code Adjuster (`Gcodetrans.html`)

| # | GORDIX Studio | beltcam | Why | Shown by |
|---|---|---|---|---|
| 1 | Every Z above 0 is rewritten to the retract height, which is 3 mm when "Change Retract Height" is off (`parseGcode`, `getRetractHeight`, `:1088-1123`). | Z is untouched unless `retract_height` is set. | Known bug (TEST_REPORT.md, gcodetrans.spec.js:312). A lower retract can hit clamps. | all cases (retract check), `adjust::tests::default_keeps_toolpath_structure_and_retract` |
| 2 | Auto Center measures the unrotated drawing but adds the offset after rotation (`centerBtn`, `:2522-2552`), and measures arcs by their end points only. | The centre is measured after rotation and scale, with arc extents. | Known bug (gcodetrans.spec.js:383). A full circle was "centred" on its start point. | `square_center_rot90`, `adjust::tests::auto_center_with_and_without_rotation` |
| 3 | The XY feed detected on load ignores moves that end where they start, so a single full circle shows the fallback F1200 (`detectFirstFeedrate`, `:1170-1182`). | Arcs count by arc length: F800 is found. | Known bug (gcodetrans.spec.js:691). Enabling feed adjustment without editing the field changed the feed. | `circle_*` cases (detected values), `adjust::tests::feed_override` |
| 4 | G91 lines are deleted and relative moves are read as absolute coordinates (`generateGcode`, `:2269-2275`). | G91 (and G90.1/G91.1, G92) are interpreted; the output is absolute G90. | Research §4 item 4: a G91 file came out as a different shape. | `relative_g91` (output equals `square_default`'s) |
| 5 | Motion lines are rebuilt from G/X/Y/Z/I/J/R/F only, so `S` on a move is lost (`compileSegmentsToGcode`, `:1759-1911`). | `S` stays on its move. | Grayscale laser files (Draw Converter writes `G1 … S<p>`) lost their power levels. | `laser_s_offset`, `adjust::tests::laser_power_and_comments_are_kept` |
| 6 | Other words on a motion line (M3, M5, T, G4 …) and its comment are lost. | Extra words are written on their own line just before the move (the order GRBL executes them in); the comment stays on the move. | Commands silently dropped from the program. | `adjust::tests::laser_power_and_comments_are_kept` |
| 7 | Every line between the first and last move of a contour is skipped, so comments and commands inside a contour disappear (`:2297-2302`). | They are kept, in order. Comment lines inside a re-layered contour are dropped, because they describe the old layers. | Commands such as M8 were lost. | `two_parts_default`, `adjust::tests::laser_power_and_comments_are_kept` |
| 8 | A line with no move is passed through verbatim when it contains `G0`-`G3`, `X`, `Y` or `Z` anywhere, e.g. `G17 G21 G90`, `G1 F500`. | G20/G21/G90/G91/G90.1/G91.1/G92 words are removed from every kept line, and lines with only `G0`-`G3`/`F` are dropped (the moves carry their own feed). | A passed-through `F` made the machine's feed differ from the one the Adjuster tracks, so later moves could run at the wrong feed; a passed-through `G91` would turn the absolute output relative. | `adjust::tests::g92_is_folded`, `adjust::tests::g91_is_converted_not_dropped` |
| 9 | The centre of an `R` arc is put on the wrong side of the chord (`findArcCenter`, `generateArcPoints`, `:1011-1086`) unless the arc is a half circle. The written `R` arc is right, but the preview, bounds, and tabs on R arcs are not: tab pieces are written with I/J on the mirrored circle. | Centre as in GRBL/LinuxCNC (positive R the short way). | Wrong cut whenever tabs land on an R arc. | `quarters_r_tabs` |
| 10 | `R` is multiplied by the scale, so a negative scale flips it to the long-way arc. | `R` is multiplied by \|scale\|. | A negative scale is a 180° turn, which does not change an arc's size. | `adjust::tests::arcs_kept_and_r_rewritten` |
| 11 | A G1 shorter than the resolution is dropped even when an arc or a plunge follows, so the arc's I/J (relative to its start) and the plunge point move. | The dropped point is still written when the next move does not simply continue in XY. | The arc centre shifted by up to the resolution. | `adjust::tests::resolution_drops_short_moves` |
| 12 | "Change Depth" re-cuts every block of cutting moves to the full new depth, so a part cut in separate passes (retract between passes) is cut to the full depth once per original pass (`applyThicknessAdjustment`, `:1215-1316`). | A block that repeats the previous contour's path is merged into the new layers; an info diagnostic says how many. | The whole cut ran 2× (or N×) for no reason. | `two_parts_depth`, `adjust::tests::depth_relayer_merges_separate_passes_and_zigzags_open_paths` |
| 13 | Re-layering an open path (no retract between layers) plunges at the far end and then cuts straight back to the start through uncut material at the new depth. | Layers of an open path alternate direction. | Straight cut through stock at full depth breaks bits. | `adjust::tests::depth_relayer_merges_separate_passes_and_zigzags_open_paths` |
| 14 | Any layer count is used (a huge count runs the tab out of memory). | Layers are clamped to 1–1000, with a note; a new depth over 30 mm gives a warning. | No infinite or runaway loops. | `adjust::tests::depth_relayer`, `robustness::zero_and_huge_layer_counts_terminate` |
| 15 | The tab position search `for (s = a; s <= b; s += 0.5)` never ends when the path is so long that adding 0.5 no longer changes `s`. | The search stops after 162 steps; on real paths the page never takes more than 161. | Hang on absurd input, found by the property test. | `robustness::nothing_panics` |
| 16 | The preview, bounds table and time are computed from coordinates that were already transformed, and transform them again (`processAndPreview`, `:2059-2188`). | `AdjustSummary` bounds and time are computed by parsing the output file. | Known display bug (gcodetrans.spec.js:347). | bounds check in `parity.rs` |
| 17 | The bounds table leaves out the moves to and from the origin at the start and end, and shows retracts as Z3. | Bounds cover every move in the output. | Simpler and true to the file. XY bounds match the page for the untransformed cases. | bounds check in `parity.rs` |
| 18 | The page's time uses each move's modal F (rapids too) on its internal data. | `estimate_parsed` gives the same number for the same input (`Estimate::page`); `AdjustSummary::estimate` is computed on the output file, whose rapids carry F2000, and also has a model with acceleration (`Estimate::realistic`). | Principle 1: estimates run on the G-code that goes to the machine. | time check in `parity.rs`, `estimate::tests` |
| 19 | Empty or invalid settings fall back to defaults (`parseFloat(...) \|\| 1`), so scale 0 means 1. | `AdjustOptions` holds numbers; 0 or non-finite scale, offsets, rotation or feeds are an `AdjustError::InvalidOption`. Out-of-range retract, tab width/height and layers are clamped as the page does, with an info diagnostic. | No silent surprises from a library API. `parity.rs` reads the page's fields the page's way. | `adjust::tests::passthrough_and_edge_cases` |
| 20 | An empty file leaves the download button disabled. | `AdjustError::EmptyInput`. | Same outcome. Text that is not G-code is passed through as the page does, with `gcode.syntax` warnings. | `garbage_default`, `adjust::tests::passthrough_and_edge_cases` |
| 21 | An arc with both I/J and R is written with both. | Written with I/J; `lint` reports `gcode.arc_radius_mismatch` if R disagrees. | Controllers differ on which one wins. | `lint::tests::each_check_fires` |
| 22 | A feed of F0 or below is written. | Not written (the modal feed stays), with `gcode.adjust.bad_feed`. | `nc::Writer` rule: no feed ≤ 0 in a file. | – |
| 23 | Inch values are converted with 4-decimal rounding before processing (`convertInchToMetric`). | Converted exactly (×25.4) while reading. | Differences are below 0.00005 mm. | `inch_default` |
| 24 | – | New options: `scale_y` (separate Y scale, e.g. belt calibration) and `flatten_arcs`. A non-uniform scale or `flatten_arcs` writes arcs as G1 chords within `arc_tolerance`. | Scope: keep arcs only when the transform allows. | `adjust::tests::arcs_kept_and_r_rewritten` |
| 25 | The downloaded file has no final newline. | It ends with one newline. | Text-file convention. | – |

Not ported (UI, belongs to `beltcam-app`): the 3D preview, the reference image overlay, theme,
language switching and the confirm dialog before downloading with tab warnings. Tab warnings are
`gcode.tab.*` diagnostics with the page's English text and named arguments for translation.

## Parameters Guide (`params.html`)

| # | GORDIX Studio | beltcam | Why | Shown by |
|---|---|---|---|---|
| 1 | The 4.0 mm depth-of-cut cap is applied to the maximum only, so acrylic with a 7 mm bit shows "4.4 ~ 4.0 mm" (`calculateParams`, `:942-960`). | The cap applies to the minimum too and the minimum is never above the maximum ("4.0 mm"), with `params.doc_capped`. | Known bug (params.spec.js:165). | 8 grid cases in `params_parity::calculator_grid_matches` |
| 2 | The slider limits the diameter to 1–7 mm. | `recommend` clamps to 1–7 mm with `params.diameter_clamped`, and returns `ParamsError` for a non-positive or NaN diameter or a flute count outside 1–4. | Library input is not limited by a slider. | `params::tests::errors_and_clamps` |
| 3 | Long material names in the reference table break over two lines. | The second line is in brackets, e.g. "Hardwood (Beech / Walnut)". | Plain text. | `params_parity::reference_table_matches` |
| 4 | – | `percent_to_s` / `s_to_percent` convert the laser table's % power to the GORDIX's S0–255, and `makita_rpm` gives the RPM for a dial (Makita's published 10,000–30,000 RPM table, whose midpoints are the page's dial thresholds). | Research §1.4 and §4 item 12. | `params::tests::dial_and_laser` |
