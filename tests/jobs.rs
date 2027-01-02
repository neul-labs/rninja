use std::time::Duration;

#[test]
fn zero_jobs_builds_both_targets() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("build.ninja"),
        "\
rule write
  command = echo built > $out
build a: write
build b: write
default a b
",
    )
    .unwrap();

    assert_cmd::Command::new(env!("CARGO_BIN_EXE_rninja"))
        .current_dir(dir.path())
        .env("RNINJA_CACHE_DIR", dir.path().join("cache"))
        .args(["-j", "0"])
        .timeout(Duration::from_secs(30))
        .assert()
        .success();

    for target in ["a", "b"] {
        let contents = std::fs::read_to_string(dir.path().join(target)).unwrap();
        assert_eq!(contents.trim(), "built");
    }
}
