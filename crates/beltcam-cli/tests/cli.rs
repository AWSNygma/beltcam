//! End-to-end tests of the `beltcam` binary.

use std::process::Command;

fn beltcam() -> Command {
    Command::new(env!("CARGO_BIN_EXE_beltcam"))
}

fn fixture(name: &str) -> String {
    format!("{}/../../tools/golden/fixtures/table_conf/{name}", env!("CARGO_MANIFEST_DIR"))
}

#[test]
fn table_defaults_matches_gordix_studio_bytes() {
    let out = beltcam().args(["table", "defaults"]).output().unwrap();
    assert!(out.status.success());
    let text = String::from_utf8(out.stdout).unwrap();
    assert!(text.starts_with(
        "TABLE1E 1460\nTABLE1S 2560\nTABLE1W 1460\nTABLE1N 2560\nTABLE1D 2947\nTABLE1X 1.0000\nTABLE1Y 1.0000\n\n"
    ));
    assert_eq!(text.matches("TABLE").count(), 35);
}

#[test]
fn table_check_prints_work_areas() {
    let out = beltcam().args(["table", "check", &fixture("full.cfg")]).output().unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains("TABLE3: N 1000 S 1000 W 2400 E 2400 D 2600"), "{stdout}");
    assert!(stdout.contains("(X ±311, Y ±1060)"), "{stdout}");
}

#[test]
fn table_check_fails_on_garbage_and_empty() {
    for f in ["garbage.cfg", "empty.cfg"] {
        let out = beltcam().args(["table", "check", &fixture(f)]).output().unwrap();
        assert_eq!(out.status.code(), Some(1), "{f}");
        assert!(String::from_utf8_lossy(&out.stderr).contains("table.cfg.empty"), "{f}");
    }
}

#[test]
fn table_check_reports_clamped_values() {
    let out = beltcam().args(["table", "check", "--json", &fixture("partial_crlf.cfg")]).output().unwrap();
    let json: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let codes: Vec<&str> = json.as_array().unwrap().iter().filter_map(|d| d["code"].as_str()).collect();
    assert!(codes.contains(&"table.cfg.clamped"), "{codes:?}");
    assert!(codes.contains(&"table.cfg.unknown_table"), "{codes:?}");
}

#[test]
fn missing_file_is_exit_2() {
    let out = beltcam().args(["table", "check", "/nonexistent/table.cfg"]).output().unwrap();
    assert_eq!(out.status.code(), Some(2));
}
