//! Malformed input must never panic, hang or produce non-finite coordinates: random bytes,
//! every fixture cut short, fixtures with random bytes changed, random DXF group codes,
//! random SVG markup and random bitmaps.

use std::path::{Path, PathBuf};

use beltcam_core::Drawing;
use beltcam_import::image::{GrayImage, Luma};
use beltcam_import::{ImportOptions, TraceOptions, TraceScale, dxf, import_auto, raster, svg};
use proptest::prelude::*;

/// Every importer fixture: this crate's golden inputs and the web test suite's copies.
fn fixtures() -> Vec<(String, Vec<u8>)> {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let mut dirs = vec![];
    if let Ok(rd) = std::fs::read_dir(root.join("tests/golden")) {
        dirs.extend(rd.filter_map(|e| e.ok()).map(|e| e.path()));
    }
    for app in ["cnc", "draw", "vc", "import"] {
        dirs.push(root.join("../../tools/golden/fixtures").join(app));
    }
    let mut out = Vec::new();
    for d in dirs {
        let Ok(rd) = std::fs::read_dir(&d) else { continue };
        for e in rd.filter_map(|e| e.ok()) {
            let p = e.path();
            let ext = p.extension().and_then(|x| x.to_str()).unwrap_or("").to_ascii_lowercase();
            if ["dxf", "svg", "png", "jpg", "jpeg", "webp", "bmp", "gif"].contains(&ext.as_str())
                && let Ok(bytes) = std::fs::read(&p)
            {
                out.push((name_of(&p), bytes));
            }
        }
    }
    assert!(out.len() > 30, "fixtures not found");
    out
}

fn name_of(p: &Path) -> String {
    p.file_name().unwrap().to_string_lossy().into_owned()
}

/// A small, fast trace for fuzzing.
fn opts() -> ImportOptions {
    ImportOptions {
        trace: TraceOptions { scale: TraceScale::MmPerPixel(0.5), ..Default::default() },
        ..Default::default()
    }
}

fn check(d: &Drawing) {
    for p in &d.paths {
        assert!(p.path.points.len() >= 2, "degenerate path");
        assert!(p.path.is_finite(), "non-finite coordinates");
    }
}

fn run(name: &str, bytes: &[u8]) {
    if let Ok(d) = import_auto(name, bytes, &opts()) {
        check(&d);
    }
}

#[test]
fn truncated_fixtures_never_panic() {
    for (name, bytes) in fixtures() {
        let n = bytes.len();
        let stride = (n / 150).max(1);
        for cut in (0..n).step_by(stride) {
            run(&name, &bytes[..cut]);
        }
    }
}

#[test]
fn known_bad_inputs_are_errors() {
    let bad: [(&str, &[u8]); 7] = [
        ("garbage.dxf", b"this is not a DXF file\nat all\n12345\n"),
        ("garbage.svg", b"this is <not an svg"),
        ("not-xml.svg", b"this is plain text, not an SVG document\n"),
        ("broken.svg", br#"<svg xmlns="http://www.w3.org/2000/svg"><rect x="0" y="0" width="10" height="10""#),
        ("corrupt.png", b"this is not a png file\nthis is not a png file\n"),
        ("empty.png", b""),
        ("binary.dxf", b"AutoCAD Binary DXF\r\n\x1a\x00\x00\x00"),
    ];
    for (name, bytes) in bad {
        assert!(import_auto(name, bytes, &opts()).is_err(), "{name} should not import");
    }
}

/// One DXF group-code pair from a vocabulary that hits every entity branch.
fn dxf_pair() -> impl Strategy<Value = (i32, String)> {
    let names = prop::sample::select(vec![
        "SECTION",
        "ENDSEC",
        "HEADER",
        "ENTITIES",
        "BLOCKS",
        "TABLES",
        "BLOCK",
        "ENDBLK",
        "LINE",
        "ARC",
        "CIRCLE",
        "ELLIPSE",
        "LWPOLYLINE",
        "POLYLINE",
        "VERTEX",
        "SEQEND",
        "SPLINE",
        "INSERT",
        "TEXT",
        "LAYER",
        "$INSUNITS",
        "B",
        "EOF",
    ]);
    let number = prop_oneof![
        (-1000.0f64..1000.0).prop_map(|v| v.to_string()),
        prop::sample::select(vec![
            "0", "1", "-1", "3", "16", "64", "1e308", "-1e308", "1e-300", "nan", "x", "", "1e9", "2.5"
        ])
        .prop_map(str::to_string),
    ];
    let code = prop::sample::select(vec![
        0, 2, 8, 9, 10, 20, 11, 21, 40, 41, 42, 44, 45, 50, 51, 62, 66, 67, 70, 71, 72, 73, 74, 230, 420,
    ]);
    (code, any::<bool>(), names, number)
        .prop_map(|(c, use_name, n, v)| (c, if c == 0 || c == 2 || (use_name && c == 9) { n.to_string() } else { v }))
}

const SVG_TAGS: &[&str] =
    &["rect", "circle", "ellipse", "line", "polyline", "polygon", "path", "g", "use", "defs", "svg", "text", "image"];
const SVG_ATTRS: &[&str] = &[
    "x",
    "y",
    "width",
    "height",
    "rx",
    "ry",
    "r",
    "cx",
    "cy",
    "x1",
    "y1",
    "x2",
    "y2",
    "points",
    "d",
    "transform",
    "viewBox",
    "href",
    "id",
];

fn svg_value() -> impl Strategy<Value = String> {
    prop_oneof![
        (-1e4f64..1e4).prop_map(|v| v.to_string()),
        prop::sample::select(vec![
            "M0 0 L10 10 Z",
            "m1 1 c 1 2 3 4 5 6 s 1 1 2 2 q 1 1 2 2 t 3 3 a 5 5 0 1 0 10 0 z",
            "M1e30 1e30 A1e30 1 0 1 1 -1e30 0",
            "rotate(45) scale(1e30)",
            "matrix(0 0 0 0 0 0)",
            "translate(nan)",
            "0,0 10,0 5,5",
            "#a",
            "50%",
            "1e999",
            "-5",
            "0 0 0 0",
            "10mm",
            "",
        ])
        .prop_map(str::to_string),
    ]
}

fn svg_attrs() -> BoxedStrategy<Vec<(&'static str, String)>> {
    prop::collection::vec((prop::sample::select(SVG_ATTRS.to_vec()), svg_value()), 0..5).boxed()
}

fn svg_element(depth: u32) -> BoxedStrategy<String> {
    let leaf = (prop::sample::select(SVG_TAGS.to_vec()), svg_attrs())
        .prop_map(|(t, a)| format!("<{t} {}/>", fmt_attrs(&a)))
        .boxed();
    if depth == 0 {
        return leaf;
    }
    prop_oneof![
        leaf,
        (
            prop::sample::select(vec!["g", "defs", "svg"]),
            svg_attrs(),
            prop::collection::vec(svg_element(depth - 1), 0..4)
        )
            .prop_map(|(t, a, kids)| format!("<{t} {}>{}</{t}>", fmt_attrs(&a), kids.concat())),
    ]
    .boxed()
}

fn fmt_attrs(a: &[(&'static str, String)]) -> String {
    let mut seen = std::collections::HashSet::new();
    a.iter().filter(|(k, _)| seen.insert(*k)).map(|(k, v)| format!("{k}=\"{v}\"")).collect::<Vec<_>>().join(" ")
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 200, ..ProptestConfig::default() })]

    #[test]
    fn random_bytes_never_panic(bytes in prop::collection::vec(any::<u8>(), 0..2000), ext in prop::sample::select(vec!["dxf", "svg", "png", "jpg", "txt"])) {
        run(&format!("f.{ext}"), &bytes);
        let _ = dxf::import(&bytes, &Default::default());
        let _ = svg::import(&bytes, &Default::default());
        let _ = raster::load(&bytes);
    }

    #[test]
    fn mutated_fixtures_never_panic(seed in any::<u64>(), flips in prop::collection::vec((any::<prop::sample::Index>(), any::<u8>()), 1..8)) {
        let all = fixtures();
        let (name, bytes) = &all[(seed % all.len() as u64) as usize];
        let mut b = bytes.clone();
        if !b.is_empty() {
            for (i, v) in flips {
                let at = i.index(b.len());
                b[at] = v;
            }
        }
        run(name, &b);
    }

    #[test]
    fn random_dxf_never_panics(pairs in prop::collection::vec(dxf_pair(), 0..300)) {
        let mut text = String::new();
        for (c, v) in &pairs {
            text.push_str(&format!("{c}\n{v}\n"));
        }
        if let Ok(d) = dxf::import(text.as_bytes(), &Default::default()) {
            check(&d);
        }
    }

    #[test]
    fn random_svg_never_panics(kids in prop::collection::vec(svg_element(2), 0..6), w in svg_value()) {
        let doc = format!(r#"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" width="{w}" viewBox="0 0 100 100">{}</svg>"#, kids.concat());
        if let Ok(d) = svg::import(doc.as_bytes(), &Default::default()) {
            check(&d);
        }
    }

    #[test]
    fn random_bitmaps_trace_cleanly(
        w in 1u32..40, h in 1u32..40, seed in any::<u64>(), threshold in any::<u8>(), smoothing in 0u8..8, min_area in 0.0f64..20.0,
    ) {
        let mut s = seed | 1;
        let img = GrayImage::from_fn(w, h, |_, _| {
            s ^= s << 13; s ^= s >> 7; s ^= s << 17;
            Luma([(s >> 32) as u8])
        });
        let d = raster::trace(&img, &TraceOptions { threshold, smoothing, min_area_px: min_area, ..Default::default() });
        check(&d);
        for p in &d.paths {
            prop_assert!(p.path.closed && p.path.points.len() >= 3);
        }
    }
}
