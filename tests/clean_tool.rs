//! The clean tool preserves generator outputs by default and never removes
//! Ninja's build logs merely because a build is being cleaned.

use std::path::Path;
use std::process::{Command, Output};

const MANIFEST: &str = "\
rule regen
  command = echo regen
  generator = 1
build build.ninja gen.out: regen src.in
rule compile
  command = echo normal
build normal.out missing.out: compile src.in
";

const PRESERVED: &[&str] = &[".ninja_log", ".ninja_deps", "src.in", "unrelated"];
const GENERATOR_OUTPUTS: &[&str] = &["build.ninja", "gen.out"];

fn fixture() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("build.ninja"), MANIFEST).unwrap();
    for file in ["gen.out", "normal.out"].iter().chain(PRESERVED) {
        std::fs::write(dir.path().join(file), "fixture").unwrap();
    }
    dir
}

fn rninja(dir: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_rninja"))
        .current_dir(dir)
        .env("RNINJA_CACHE_DIR", dir.join("cache"))
        .args(args)
        .output()
        .unwrap()
}

fn stdout(output: &Output) -> String {
    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn assert_present(dir: &Path, files: &[&str]) {
    for file in files {
        assert!(dir.join(file).is_file(), "{file} must be preserved");
    }
}

fn assert_absent(dir: &Path, files: &[&str]) {
    for file in files {
        assert!(!dir.join(file).exists(), "{file} must be removed");
    }
}

#[test]
fn clean_preserves_generators_and_logs() {
    let dir = fixture();
    let dir = dir.path();

    assert_eq!(
        stdout(&rninja(dir, &["-t", "clean"])),
        "Cleaning... 1 files.\n"
    );
    assert_present(dir, PRESERVED);
    assert_present(dir, GENERATOR_OUTPUTS);
    assert_absent(dir, &["normal.out", "missing.out"]);

    assert_eq!(
        stdout(&rninja(dir, &["-t", "clean"])),
        "Cleaning... 0 files.\n"
    );
}

#[test]
fn clean_g_removes_generator_outputs_but_preserves_logs() {
    let dir = fixture();
    let dir = dir.path();

    assert_eq!(
        stdout(&rninja(dir, &["-t", "clean", "-g"])),
        "Cleaning... 3 files.\n"
    );
    assert_absent(dir, GENERATOR_OUTPUTS);
    assert_absent(dir, &["normal.out", "missing.out"]);
    assert_present(dir, PRESERVED);
}

#[test]
fn clean_dry_run_counts_without_removing_anything() {
    let dir = fixture();
    let dir = dir.path();

    assert_eq!(
        stdout(&rninja(dir, &["-n", "-t", "clean"])),
        "Cleaning... 1 files.\n"
    );
    assert_present(dir, GENERATOR_OUTPUTS);
    assert_present(dir, PRESERVED);
    assert_present(dir, &["normal.out"]);

    assert_eq!(
        stdout(&rninja(dir, &["-n", "-t", "clean", "-g"])),
        "Cleaning... 3 files.\n"
    );
    assert_present(dir, GENERATOR_OUTPUTS);
    assert_present(dir, PRESERVED);
    assert_present(dir, &["normal.out"]);
    assert_absent(dir, &["missing.out"]);
}

#[test]
fn clean_verbose_lists_only_existing_outputs_to_remove() {
    let dir = fixture();
    let dir = dir.path();

    assert_eq!(
        stdout(&rninja(dir, &["-v", "-t", "clean"])),
        "Remove normal.out\nCleaning... 1 files.\n"
    );
    assert_present(dir, GENERATOR_OUTPUTS);
    assert_present(dir, PRESERVED);
    assert_absent(dir, &["normal.out"]);
}

#[test]
fn clean_verbose_dry_run_with_g_lists_all_existing_outputs() {
    let dir = fixture();
    let dir = dir.path();

    let text = stdout(&rninja(dir, &["-n", "-v", "-t", "clean", "-g"]));
    let mut lines: Vec<_> = text.lines().collect();
    assert_eq!(lines.pop(), Some("Cleaning... 3 files."));
    lines.sort_unstable();
    assert_eq!(
        lines,
        ["Remove build.ninja", "Remove gen.out", "Remove normal.out"]
    );
    assert_present(dir, GENERATOR_OUTPUTS);
    assert_present(dir, PRESERVED);
    assert_present(dir, &["normal.out"]);
    assert_absent(dir, &["missing.out"]);
}

#[test]
fn g_is_not_a_build_or_other_tool_option() {
    let dir = fixture();
    let dir = dir.path();

    for args in [&["-g"][..], &["-t", "rules", "-g"][..]] {
        assert!(
            !rninja(dir, args).status.success(),
            "unexpected success: {args:?}"
        );
    }
    assert_present(dir, GENERATOR_OUTPUTS);
    assert_present(dir, PRESERVED);
    assert_present(dir, &["normal.out"]);
}
