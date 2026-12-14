//! In --json mode, fatal errors must also be reported as a JSON error event.

use std::process::Command;

#[test]
fn missing_build_file_emits_one_json_error_event() {
    let dir = tempfile::tempdir().unwrap();

    let output = Command::new(env!("CARGO_BIN_EXE_rninja"))
        .current_dir(dir.path())
        .env("RNINJA_CACHE_DIR", dir.path().join("cache"))
        .arg("--json")
        .output()
        .unwrap();

    assert!(!output.status.success());
    let stdout = String::from_utf8(output.stdout).unwrap();
    let errors: Vec<serde_json::Value> = stdout
        .lines()
        .map(|line| serde_json::from_str(line).expect("stdout line is JSON"))
        .filter(|event: &serde_json::Value| event["type"] == "error")
        .collect();
    assert_eq!(errors.len(), 1, "stdout: {stdout}");
    assert!(
        errors[0]["message"]
            .as_str()
            .unwrap()
            .contains("build.ninja"),
        "{}",
        errors[0]
    );
}

#[test]
fn missing_build_file_without_json_prints_nothing_on_stdout() {
    let dir = tempfile::tempdir().unwrap();

    let output = Command::new(env!("CARGO_BIN_EXE_rninja"))
        .current_dir(dir.path())
        .env("RNINJA_CACHE_DIR", dir.path().join("cache"))
        .output()
        .unwrap();

    assert!(!output.status.success());
    assert!(output.stdout.is_empty());
}
