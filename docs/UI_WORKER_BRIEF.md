# Brief for app-page and CLI workers (milestone 1 integration)

The library crates are done: `beltcam-core`, `beltcam-import`, `beltcam-cut`, `beltcam-draw`,
`beltcam-vcarve`, `beltcam-gcode`. Each has a `PARITY.md` and doc comments; read the lib.rs and
option structs of the crates you use. `docs/ARCHITECTURE.md` explains the design. Your job is to
expose **every** feature of the original GORDIX Studio page in the beltcam UI (or CLI), using
those crates, with nothing re-implemented that a crate already does.

Feature checklists — what the original page lets a user do — are the web tests in
`~/Documents/gordix-studio-offline-tests/tests/<page>.spec.js` and the originals in
`~/Documents/gordix-studio-offline/<page>.html`. Everything there must be possible in beltcam,
plus the beltcam additions the crates offer (true size, join open paths, travel optimisation,
flat bottom, stay-down links, safe Z, laser max S, etc.). Defaults = the crates' defaults.

## App page rules (`crates/beltcam-app`)

- You own only `src/pages/<yours>.rs` (you may split it into `src/pages/<yours>/*.rs`) and
  `tests/ui_<yours>.rs` plus snapshots it writes in `tests/snapshots/<yours>_*.png`. Do not edit
  other files. If you need a change in a shared file (`app.rs`, `job.rs`, `preview.rs`,
  `widgets.rs`, `io.rs`, `i18n.rs`, `Cargo.toml`), work around it locally and list the request
  in your report.
- The page struct and `ui(&mut self, ui, lang, io, ctx)` signature already exist as
  placeholders; keep them. Page state must be `Serialize + Deserialize + Default` (it is saved
  between sessions); put loaded file bytes, results and preview state behind `#[serde(skip)]`.
- Layout like the other pages: a left `egui::Panel::left` with inputs/settings in collapsible
  sections, a right `egui::Panel::right` with `JobPanel::summary_ui` (summary, checks, save),
  and `egui::CentralPanel` with `JobPanel::preview_ui` (see `src/job.rs`). Show the imported
  outlines and highlight selected parts in the preview.
- Results: after any setting change, regenerate and build `JobResult::from_output(out, ctx,
  tool_diameter)` or `JobResult::from_error(code, msg)`. Regenerate only when inputs actually
  changed (compare with the last inputs), never every frame. If a generator can be slow on big
  inputs (V-carve, relief, hatch), use an explicit "Update toolpath" button as the original did.
- Files: `io.open(ctx, "<purpose>", filters)` and `io.take("<purpose>")` (see `src/io.rs`);
  import with `beltcam_import::import_auto`. Show import diagnostics and the detected size and
  units. Saved file name like the original (e.g. `<stem>.gcode`).
- Text: add a `TEXT` table in your module with keys `<page>.*` in EN / 繁體中文 / 日本語 (take the
  original page's own strings where they exist). Never hard-code user-visible English.
  After adding Chinese/Japanese text run `python3 tools/fonts/subset.py` (it rebuilds the bundled
  font from all sources; missing glyphs make tests panic).
- Accessibility: every input needs a label (`.labelled_by(label.id)` for DragValues). The UI
  tests fail otherwise.
- Tests (`tests/ui_<yours>.rs`, egui_kittest, see `tests/ui.rs` for the harness pattern):
  drive the page like a user — load a fixture from `tools/golden/fixtures/` by putting it
  straight into page state through a small `pub fn load_bytes(&mut self, name, bytes)` method on
  your page (file dialogs cannot run in tests), change settings, and assert on the resulting
  G-code/diagnostics and on visible labels. Write snapshots for the main states in all three
  languages and **look at them** (read the PNG) to check layout; fix overlaps and clipped text.
  Skip snapshots when `CI` is set (copy the `snapshot()` helper).
- Use `export CARGO_TARGET_DIR=/tmp/beltcam-target-ui-<yours>`. Run `cargo fmt -p beltcam-app`,
  `cargo clippy -p beltcam-app --all-targets -- -D warnings`, `cargo test -p beltcam-app --test
  ui_<yours>` and `cargo build -p beltcam-app --target wasm32-unknown-unknown`. Other workers
  edit other page files at the same time, so if the crate fails to compile because of another
  page, wait a minute and retry; do not fix their file.
- Do not `git commit`.

## Report back (concise)
Features exposed (with the original's feature list ticked off), anything missing and why, test
counts and results, snapshot file names, requests for shared files, bugs found in library crates
(with a failing input; do not fix other crates yourself).
