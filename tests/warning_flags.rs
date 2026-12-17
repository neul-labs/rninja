//! `-w FLAG` takes Ninja's warning flags (`dupbuild=err`, `dupbuild=warn`,
//! `phonycycle=err`, `list`) and can be repeated.

use std::path::Path;
use std::process::{Command, Output};

/// Two edges produce `a`; the second also produces `b`.
const DUPLICATE_OUTPUT_MANIFEST: &str = "\
rule first
  command = echo first $out
rule second
  command = echo second $out
build a: first x
build a b: second y
";

const SIMPLE_MANIFEST: &str = "\
rule cc
  command = echo cc $out
build out: cc in
";

fn rninja(dir: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_rninja"))
        .current_dir(dir)
        .env("RNINJA_CACHE_DIR", dir.join("cache"))
        .args(args)
        .output()
        .unwrap()
}

fn dir_with_manifest(manifest: &str) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("build.ninja"), manifest).unwrap();
    dir
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

#[test]
fn warning_list_prints_the_supported_flags() {
    let dir = tempfile::tempdir().unwrap();

    let output = rninja(dir.path(), &["-w", "list"]);

    let stdout = text(&output.stdout);
    assert!(output.status.success(), "stderr: {}", text(&output.stderr));
    assert!(stdout.starts_with("warning flags:\n"), "stdout: {stdout}");
    assert!(stdout.contains("dupbuild={err,warn}"), "stdout: {stdout}");
    assert!(stdout.contains("phonycycle=err"), "stdout: {stdout}");
}

#[test]
fn warning_flag_can_be_repeated() {
    let dir = dir_with_manifest(SIMPLE_MANIFEST);

    let output = rninja(
        dir.path(),
        &[
            "-w",
            "dupbuild=err",
            "-w",
            "phonycycle=err",
            "-t",
            "commands",
            "out",
        ],
    );

    assert!(output.status.success(), "stderr: {}", text(&output.stderr));
    assert_eq!(text(&output.stdout), "echo cc out\n");
}

#[test]
fn unknown_warning_flag_is_an_error_naming_the_flag() {
    let dir = dir_with_manifest(SIMPLE_MANIFEST);

    let output = rninja(dir.path(), &["-w", "dupbuld=warn", "-t", "commands", "out"]);

    let stderr = text(&output.stderr);
    assert!(!output.status.success());
    assert!(
        stderr.contains("unknown warning flag 'dupbuld=warn'"),
        "stderr: {stderr}"
    );
    assert!(output.stdout.is_empty(), "stdout: {}", text(&output.stdout));
}

#[test]
fn unknown_warning_flag_in_json_mode_emits_a_json_error_event() {
    let dir = dir_with_manifest(SIMPLE_MANIFEST);

    let output = rninja(dir.path(), &["--json", "-w", "bogus"]);

    assert!(!output.status.success());
    let stdout = text(&output.stdout);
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
            .contains("unknown warning flag 'bogus'"),
        "{}",
        errors[0]
    );
}

#[test]
fn duplicate_output_is_an_error_by_default() {
    let dir = dir_with_manifest(DUPLICATE_OUTPUT_MANIFEST);

    for args in [
        &["-t", "commands", "a"][..],
        &["-w", "dupbuild=err", "-t", "commands", "a"][..],
        &[
            "-w",
            "dupbuild=warn",
            "-w",
            "dupbuild=err",
            "-t",
            "commands",
            "a",
        ][..],
    ] {
        let output = rninja(dir.path(), args);
        let stderr = text(&output.stderr);
        assert!(!output.status.success(), "{args:?} succeeded");
        assert!(
            stderr.contains("multiple rules generate 'a'"),
            "{args:?} stderr: {stderr}"
        );
    }
}

#[test]
fn dupbuild_warn_warns_and_keeps_the_first_edge() {
    let dir = dir_with_manifest(DUPLICATE_OUTPUT_MANIFEST);

    let output = rninja(
        dir.path(),
        &["-w", "dupbuild=warn", "-t", "commands", "a", "b"],
    );

    let stderr = text(&output.stderr);
    assert!(output.status.success(), "stderr: {stderr}");
    assert!(
        stderr.contains(
            "ninja: warning: multiple rules generate a. \
             builds involving this target will not be correct; continuing anyway"
        ),
        "stderr: {stderr}"
    );
    // `a` comes from the first edge. The second edge still builds `b`, and
    // its $out no longer names `a`.
    assert_eq!(text(&output.stdout), "echo first a\necho second b\n");
}
