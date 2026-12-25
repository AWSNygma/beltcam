# beltcam

G-code for the [Cubiio GORDIX](https://www.kickstarter.com/projects/cubiio/gordix-large-format-desktop-cnc-without-rails),
the rail-free, belt-driven portable CNC router, laser engraver and pen plotter.

beltcam is one Rust program that does what the six [GORDIX Studio](https://kiilainc.github.io/Gordix-studio/)
web tools do, as a desktop app, an offline web app and a command-line tool:

| GORDIX Studio page | beltcam |
|---|---|
| Cut Converter | Cut: DXF/SVG/image → laser, outside, inside and pocket cuts with tabs |
| Draw Converter | Draw: pen plotting and laser engraving, hatch and grayscale fill, single-line |
| V-Carve & Relief | V-Carve: V-bit carving and grayscale relief |
| Gcode Adjuster | Adjust: move, scale, rotate, re-depth and re-feed existing G-code |
| Parameters Guide | Feeds and speeds for the Makita router and laser settings |
| Table Configurator | Table: edit `table.cfg` and see the working area |

**Status: milestone 1 in progress (parity with GORDIX Studio plus reliability fixes).** Not yet
tested on a real machine. Check every file in the preview before running it.

> beltcam is an unofficial project. It is not made, endorsed or supported by Cubiio / Muherz.
> GORDIX is their trademark. It started as a port of GORDIX Studio (MIT, © GORDIX || cubiio).

## Design

See [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md). In short: every check (preview, simulation,
working-area limits, time estimate, linting) runs on the parsed G-code that will actually be
written, files import at their true size, and the G-code writer cannot emit NaN, zero feeds
or out-of-range laser power.

## Build

```sh
cargo run -p beltcam-app --release     # desktop app
cargo run -p beltcam-cli -- --help     # command line
cargo test --workspace
```

## License

MIT. See [LICENSE](LICENSE).
