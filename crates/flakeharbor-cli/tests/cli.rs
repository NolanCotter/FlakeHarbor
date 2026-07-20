use std::{path::PathBuf, process::Command};
use tempfile::tempdir;

fn bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_flakeharbor"))
}
#[test]
fn ingests_then_reports_json() {
    let dir = tempdir().unwrap();
    let db = dir.path().join("history.db");
    let fixture = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/junit/run-01.xml");
    let status = Command::new(bin())
        .args([
            "--database",
            db.to_str().unwrap(),
            "ingest",
            "--run-id",
            "first",
            fixture.to_str().unwrap(),
        ])
        .status()
        .unwrap();
    assert!(status.success());
    let output = Command::new(bin())
        .args([
            "--database",
            db.to_str().unwrap(),
            "report",
            "--format",
            "json",
        ])
        .output()
        .unwrap();
    assert!(output.status.success());
    assert!(String::from_utf8_lossy(&output.stdout).contains("always_passes"));
}
#[test]
fn malformed_input_names_file() {
    let fixture =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/junit/malformed.xml");
    let output = Command::new(bin())
        .args(["ingest", fixture.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("malformed.xml"));
}

#[test]
fn recursive_history_detects_alternating_test_and_filters() {
    let dir = tempdir().unwrap();
    let db = dir.path().join("history.db");
    let fixtures = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/junit");
    for run in ["01", "02", "03", "04"] {
        let fixture = fixtures.join(format!("run-{run}.xml"));
        let output = Command::new(bin())
            .args([
                "--database",
                db.to_str().unwrap(),
                "ingest",
                "--run-id",
                run,
                "--branch",
                "main",
                fixture.to_str().unwrap(),
            ])
            .output()
            .unwrap();
        assert!(output.status.success());
    }
    let output = Command::new(bin())
        .args([
            "--database",
            db.to_str().unwrap(),
            "report",
            "--format",
            "json",
            "--minimum-runs",
            "3",
            "--branch",
            "main",
            "--suite",
            "unit.auth",
            "--test",
            "alternates",
        ])
        .output()
        .unwrap();
    assert!(output.status.success());
    let json = String::from_utf8_lossy(&output.stdout);
    assert!(json.contains("alternates"));
    assert!(json.contains("\"transition_count\": 3"));
}

#[test]
fn compare_emits_machine_readable_signal() {
    let fixtures = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/junit");
    let output = Command::new(bin())
        .args([
            "compare",
            fixtures.join("run-01.xml").to_str().unwrap(),
            fixtures.join("run-04.xml").to_str().unwrap(),
            "--format",
            "json",
        ])
        .output()
        .unwrap();
    assert!(output.status.success());
    assert!(String::from_utf8_lossy(&output.stdout).contains("regression_signal"));
}
