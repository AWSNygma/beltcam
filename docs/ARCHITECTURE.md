# beltcam architecture

beltcam turns drawings and images into G-code for the Cubiio GORDIX (rail-free, belt-driven
router / 10 W laser / pen plotter), and checks and adjusts G-code from other programs. It
replaces the six GORDIX Studio web apps with one Rust program that runs as a desktop app, a
web app (WebAssembly, works offline) and a command-line tool.

## Principles

1. **The G-code is the single source of truth.** Generators write G-code text. The preview,
   simulation, time estimate, working-area check and linter all run on the *parsed* G-code
   (`beltcam_gcode::parse` → `beltcam_core::Toolpath`), so every check sees exactly what the
   machine will run, whichever generator or outside program made it.
2. **True size by default.** Importers return drawings in millimetres at the size the file
   declares (`$INSUNITS`, SVG `width`/`viewBox` units). Rescaling is an explicit user choice
   (`Placement::scale`). Unknown units are reported, never guessed silently.
3. **No invalid numbers reach the file.** All G-code goes through `beltcam_core::nc::Writer`,
   which rejects NaN/inf coordinates, zero/negative feeds and laser power outside 0..=255.
4. **Only commands GORDIX Studio already emits, by default:** `G0 G1 G21 G90 M03 M05`, `S`
   0..=255, `F`, comments with `;` or `( )`. The firmware is undocumented, so anything else
   (arcs, `M4`, dwell) is opt-in and labelled as untested.
5. **Library crates are pure.** No file system, threads, clocks or UI in library crates; they
   take bytes and return values, and all build for `wasm32-unknown-unknown`.
6. **Report, don't hide.** Problems become `Diagnostic`s with a stable code, English text and
   arguments the UI can translate (EN / 中文 / 日本語, like GORDIX Studio).

## Coordinates

Millimetres. Origin at the **table centre** (GORDIX work origin). +X right, +Y away from the
operator (up on screen). Z = 0 at the material top, negative into the material.

## Crates

| Crate | Replaces | Owns |
|---|---|---|
| `beltcam-core` | – | geometry (`Point`, `Path`, `Bounds`, `Transform`), `Units`, `Drawing` + `Placement`, `Toolpath`, `nc::Writer`, `machine` (`table.cfg`, working area, limits), `Diagnostic`, `JobOutput` |
| `beltcam-import` | DXF/SVG/bitmap import in CNC, draw, vc | `dxf`, `svg`, `raster` (load + threshold + contour trace), `import_auto` |
| `beltcam-cut` | `CNC.html` Cut Converter | part tree (containment/nesting), laser / outside / inside / pocket, tabs, multi-pass depth, ordering, linking |
| `beltcam-draw` | `draw.html` Draw Converter | pen/laser drawing: contours, hatch fill, grayscale power hatch, single-line (centreline), pen offset, SVG export |
| `beltcam-vcarve` | `vc.html` V-Carve & Relief | V-carve (medial axis), line V-carve, grayscale relief, tool geometry |
| `beltcam-gcode` | `Gcodetrans.html` + `params.html` | G-code parser → `Toolpath`, adjuster (transform/depth/feed/retract/tabs/resolution), linter, time estimate, feeds-and-speeds and laser parameter tables |
| `beltcam-cli` | – | `beltcam` command: `cut`, `draw`, `vcarve`, `adjust`, `check`, `table` |
| `beltcam-app` | all six pages + `table_conf.html` | eframe/egui UI, native and web |

Dependency direction: `core` ← `import` ← (`cut`, `draw`, `vcarve`); `core` ← `gcode`;
`cli` and `app` depend on everything. Generators do not depend on each other.

## Public API contract (what `cli` and `app` call)

```rust
// beltcam-import
pub fn import_auto(file_name: &str, bytes: &[u8], opts: &ImportOptions) -> Result<Drawing, ImportError>;
pub mod dxf    { pub fn import(bytes: &[u8], opts: &DxfOptions) -> Result<Drawing, ImportError>; }
pub mod svg    { pub fn import(bytes: &[u8], opts: &SvgOptions) -> Result<Drawing, ImportError>; }
pub mod raster {
    pub fn load(bytes: &[u8]) -> Result<image::GrayImage, ImportError>;   // alpha composited on white
    pub fn trace(img: &image::GrayImage, opts: &TraceOptions) -> Drawing;  // contours in mm, Y up
}

// beltcam-cut
pub fn build_parts(drawing: &Drawing) -> Vec<Part>;          // closed/open, nesting depth, parent
pub fn generate(parts: &[Part], job: &CutJob) -> Result<JobOutput, CutError>;

// beltcam-draw
pub fn generate(input: &DrawInput, job: &DrawJob) -> Result<JobOutput, DrawError>;
pub fn export_svg(input: &DrawInput, job: &DrawJob) -> Result<String, DrawError>;

// beltcam-vcarve
pub fn vcarve(paths: &[Path], job: &VCarveJob) -> Result<JobOutput, VCarveError>;
pub fn relief(img: &image::GrayImage, job: &ReliefJob) -> Result<JobOutput, VCarveError>;

// beltcam-gcode
pub fn parse(text: &str) -> Parsed;                               // toolpath + diagnostics + units seen
pub fn adjust(text: &str, opts: &AdjustOptions) -> Result<JobOutput, AdjustError>;
pub fn lint(parsed: &Parsed, ctx: &LintContext) -> Diagnostics;   // includes working-area check
pub fn estimate(tp: &Toolpath, limits: &MachineLimits) -> Estimate;
pub mod params { /* router feeds & speeds, laser table */ }
```

Exact option structs live in each crate; every option struct is `Serialize + Deserialize +
Default`, with defaults equal to GORDIX Studio's defaults.

## Parity with GORDIX Studio

Each generator crate has `tests/golden/`: inputs (from the GORDIX Studio test suite) and the G-code
the original web app produced for them, captured with `tools/golden/*.js` (Playwright driving
the original pages). Tests compare toolpaths **geometrically** (parsed moves, tolerance
0.01 mm) rather than as text. Every intentional difference — bug fixes, true-size import,
safer linking — is listed in that crate's `PARITY.md` with the reason.
