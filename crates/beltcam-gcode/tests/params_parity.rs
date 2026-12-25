//! Parity with GORDIX Studio's Parameters Guide (`params.html`), captured by
//! `tools/golden/gcode.js` into `tests/golden/params/reference.json`: the calculator over a grid
//! of 7 materials × 6 diameters × 4 flute counts × 3 cutter types, each material's default bit,
//! the material reference table and the laser table in three languages.

use beltcam_gcode::params::{
    self, CutterType, LaserProcess, Material, RouterInput, laser_rows, recommend, reference_table,
};
use serde_json::Value;

fn reference() -> Value {
    let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden/params/reference.json");
    serde_json::from_str(&std::fs::read_to_string(p).unwrap()).unwrap()
}

fn cutter(s: &str) -> CutterType {
    match s {
        "upcut" => CutterType::Upcut,
        "downcut" => CutterType::Downcut,
        _ => CutterType::Straight,
    }
}

fn doc_range(text: &str) -> (f64, f64) {
    let nums: Vec<f64> = text.trim_end_matches(" mm").split(" ~ ").map(|v| v.parse().unwrap()).collect();
    (nums[0], *nums.last().unwrap())
}

#[test]
fn calculator_grid_matches() {
    let r = reference();
    let tips = &r["tips"];
    let mut fixed = 0;
    let grid = r["calculator"].as_array().unwrap();
    assert_eq!(grid.len(), 504);
    for c in grid {
        let input = RouterInput {
            material: Material::from_id(c["material"].as_str().unwrap()).unwrap(),
            diameter: c["diameter"].as_f64().unwrap(),
            flutes: c["flutes"].as_u64().unwrap() as u8,
            cutter: cutter(c["cutter"].as_str().unwrap()),
        };
        let a = recommend(&input).unwrap();
        let ctx = format!("{c}");
        assert_eq!(a.dial.to_string(), c["dial"].as_str().unwrap(), "{ctx}");
        assert_eq!(a.rpm_text(), c["rpm"].as_str().unwrap(), "{ctx}");
        assert_eq!(a.feed_text(), c["feed"].as_str().unwrap(), "{ctx}");
        assert_eq!(a.diameter_text(), c["diameterText"].as_str().unwrap(), "{ctx}");
        assert_eq!(a.feed_capped, c["warning"].as_bool().unwrap(), "{ctx}");
        assert_eq!(a.tip.en, tips[c["cutter"].as_str().unwrap()].as_str().unwrap(), "{ctx}");
        let page_doc = c["doc"].as_str().unwrap();
        let (lo, hi) = doc_range(page_doc);
        if lo > hi {
            // Fixed: the page applied the 4.0 mm cap to the maximum only ("4.4 ~ 4.0 mm").
            assert_eq!(a.doc_text(), format!("{hi:.1} mm"), "{ctx}");
            assert!(a.doc_max <= params::MAX_DOC);
            assert_eq!(a.diagnostics.with_code("params.doc_capped").count(), 1);
            fixed += 1;
        } else {
            assert_eq!(a.doc_text(), page_doc, "{ctx}");
        }
    }
    assert_eq!(fixed, 8, "acrylic with a 7 mm up-cut or down-cut bit shows the DOC bug on the page");
}

#[test]
fn material_defaults_match() {
    for d in reference()["defaults"].as_array().unwrap() {
        let m = Material::from_id(d["material"].as_str().unwrap()).unwrap();
        let i = RouterInput::for_material(m);
        assert_eq!(i.diameter.to_string(), d["diameter"].as_str().unwrap(), "{m:?}");
        assert_eq!(u64::from(i.flutes), d["flutes"].as_u64().unwrap(), "{m:?}");
        assert_eq!(i.cutter, cutter(d["cutter"].as_str().unwrap()), "{m:?}");
        let a = recommend(&i).unwrap();
        assert_eq!(a.feed_text(), d["feed"].as_str().unwrap());
        assert_eq!(a.doc_text(), d["doc"].as_str().unwrap());
    }
}

#[test]
fn reference_table_matches() {
    let r = reference();
    let rows = r["referenceTable"].as_array().unwrap();
    assert_eq!(rows.len(), reference_table().len());
    let range = |a: f64, b: f64| {
        let f = params::format_thousands;
        if a == b { f(a) } else { format!("{} ~ {}", f(a), f(b)) }
    };
    for (row, ours) in rows.iter().zip(reference_table()) {
        let cells: Vec<&str> = row["cells"].as_array().unwrap().iter().filter_map(Value::as_str).collect();
        assert_eq!(cells[1], ours.bit.en);
        assert_eq!(row["rpm"].as_str().unwrap(), range(ours.rpm.0, ours.rpm.1));
        let dial = if ours.dial.0 == ours.dial.1 {
            ours.dial.0.to_string()
        } else {
            format!("{} ~ {}", ours.dial.0, ours.dial.1)
        };
        assert_eq!(row["dial"].as_str().unwrap(), dial);
        assert_eq!(cells[3], format!("{} ~ {}", ours.feed.0, ours.feed.1));
        let doc = if ours.doc.0 == ours.doc.1 {
            format!("{:.1}", ours.doc.0)
        } else {
            format!("{:.1} ~ {:.1}", ours.doc.0, ours.doc.1)
        };
        assert_eq!(cells[4], doc);
        assert_eq!(cells[5], ours.note.en);
        // Names: the page breaks long names over two lines; beltcam puts the second line in brackets.
        assert_eq!(cells[0].replace(' ', ""), ours.name.en.replace([' ', '(', ')'], ""));
    }
}

#[test]
fn laser_table_matches_in_every_language() {
    let r = reference();
    for (process, key) in [(LaserProcess::Cut, "cut"), (LaserProcess::Engrave, "engrave")] {
        for lang in ["en", "zh", "ja"] {
            let page = r["laser"][format!("{key}_{lang}")].as_array().unwrap();
            let ours: Vec<_> = laser_rows(process).collect();
            assert_eq!(page.len(), ours.len());
            for (p, o) in page.iter().zip(ours) {
                let cells: Vec<&str> = p.as_array().unwrap().iter().filter_map(Value::as_str).collect();
                assert_eq!(cells[0], o.material.get(lang));
                assert_eq!(cells[1], format!("{}%", o.power_percent));
                assert_eq!(cells[2], o.speed.to_string());
                assert_eq!(cells[3], o.passes.to_string());
                assert_eq!(cells[4], o.air.get(lang));
            }
        }
    }
}
