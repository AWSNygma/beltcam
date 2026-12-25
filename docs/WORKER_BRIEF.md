# Brief for crate workers (milestone 1: parity + reliability fixes)

You are porting one part of GORDIX Studio (six web apps for the Cubiio GORDIX belt-driven CNC)
to Rust, in the `beltcam` workspace at `~/beltcam`. Read these first:

- `~/beltcam/docs/ARCHITECTURE.md` — principles, coordinates, crate layout, public API contract.
- `~/beltcam/crates/beltcam-core/src/*.rs` — shared types you must use (`Point`, `Path`,
  `Bounds`, `Transform`, `Units`, `Drawing`/`DrawingPath`/`Placement`, `Toolpath`, `nc::Writer`,
  `machine`, `Diagnostic`, `JobOutput`).
- `~/Documents/gordix-rust-research/RESEARCH.md` — §1.4 is the de-facto G-code spec per app,
  §4 the improvement list. Cite `file:line` of the original when you port logic.
- `~/Documents/gordix-studio-offline-tests/TEST_REPORT.md` — bugs found in the originals, and
  `tests/<app>.spec.js` there, which document every feature and its expected behaviour.
- The original pages: `~/Documents/gordix-studio-offline/<page>.html` (MIT, © GORDIX || cubiio).

## Rules

- **Own only your crate** (`crates/<yours>/`), plus `tools/golden/<yours>.js`. Do not edit
  `beltcam-core`, other crates, the root `Cargo.toml`, `docs/ARCHITECTURE.md` or CI. If you
  need something in core, implement it privately in your crate and list the suggestion in
  your report. Do not `git commit`; the coordinator commits.
- Dependencies: prefer the ones already in root `[workspace.dependencies]` (use
  `dep.workspace = true`). If you truly need another, add it to *your* crate's Cargo.toml
  with an explicit version and say why in your report. Everything must build for
  `wasm32-unknown-unknown` (`cargo build -p <yours> --target wasm32-unknown-unknown`).
- Other workers build at the same time. Always use your own target dir:
  `export CARGO_TARGET_DIR=/tmp/beltcam-target-<yours>`.
- No file system, threads, clocks or randomness in library code. Pure functions over bytes
  and values. No `unwrap()`/`expect()`/indexing that can panic on user input; malformed input
  becomes an `Err` or a `Diagnostic`. No infinite loops on any input (clamp iteration counts,
  e.g. step-down 0 must not loop forever).
- Option structs: `#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]` + `Default`
  whose values equal GORDIX Studio's defaults. Doc-comment every public item, in plain English.
- Must pass: `cargo fmt -p <yours>`, `cargo clippy -p <yours> --all-targets -- -D warnings`,
  `cargo test -p <yours>`, and the wasm build above.

## Parity with the original (required)

1. Write `tools/golden/<yours>.js` (Node + Playwright; `cd ~/beltcam/tools/golden && npm i`
   is done, it uses the installed Google Chrome with `channel: 'chrome'`). It opens the
   original page from `process.env.GORDIX_STUDIO_DIR || ~/Documents/gordix-studio-offline`,
   loads inputs from `tools/golden/fixtures/<app>/` (copied from the web test suite; add more
   if you need them), applies settings through the UI the way the web tests do, and writes
   for each case into `crates/<yours>/tests/golden/<case>/`:
   - `settings.json` — the settings used, in the original's terms;
   - `reference.gcode` (or other output the app downloads);
   - where useful, `reference-paths.json` — the geometry the page held after import
     (read from page globals with `page.evaluate`), so generator crates can be tested on the
     exact same input geometry without depending on the import crate.
   Aim for 10–25 cases covering every mode and option. Keep files small.
2. Write `crates/<yours>/tests/parity.rs` that runs each case through your crate and
   compares **parsed geometry**, not text: same sequence of cutting moves within 0.01 mm
   (or a stated tolerance), same depths, feeds and laser powers. Write a tiny local G-code
   reader in the test for this (the `beltcam-gcode` crate is being written in parallel).
3. Where the original is buggy (see TEST_REPORT.md) or unsafe, **fix it** and do not match
   it. List every intentional difference in `crates/<yours>/PARITY.md`: what the original
   does, what beltcam does, why, and which test shows it. The parity test must assert the
   *new* behaviour for those cases.

## Report back (concise)

- Public API you implemented (signatures), and how it differs from ARCHITECTURE.md if at all.
- Features ported, with the original `file:line` ranges; anything not ported and why.
- Test counts (unit, parity cases), and the result of fmt / clippy / test / wasm build.
- Intentional differences (summary of PARITY.md).
- Suggested changes to `beltcam-core`.
