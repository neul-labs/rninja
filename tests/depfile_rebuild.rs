//! Headers that only a depfile lists take part in the up-to-date check:
//! editing one rebuilds the object, as in Ninja (#43).
#![cfg(unix)]

use std::fs::{self, File};
use std::path::Path;
use std::process::{Command, Output};
use std::time::Duration;

/// `foo.h` appears only in the depfile the command writes, never in the
/// manifest. Each compile appends a line to `compiles`.
const MANIFEST: &str = "\
rule cc
  command = cat $in foo.h > $out && echo \"$out: $in foo.h\" > $out.d && echo $out >> compiles
  depfile = $out.d
  deps = gcc
build foo.o: cc foo.c
default foo.o
";

fn rninja(dir: &Path) -> Output {
    let out = Command::new(env!("CARGO_BIN_EXE_rninja"))
        .current_dir(dir)
        .env("RNINJA_CACHE_DIR", dir.join("cache"))
        .env("RNINJA_CACHE_ENABLED", "false")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "rninja failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    out
}

fn compiles(dir: &Path) -> usize {
    fs::read_to_string(dir.join("compiles"))
        .unwrap_or_default()
        .lines()
        .count()
}

/// Give `path` an mtime clearly after `foo.o`'s, independent of the
/// filesystem's timestamp resolution.
fn touch_after_output(dir: &Path, path: &Path) {
    let built = fs::metadata(dir.join("foo.o")).unwrap().modified().unwrap();
    File::options()
        .write(true)
        .open(path)
        .unwrap()
        .set_modified(built + Duration::from_secs(2))
        .unwrap();
}

#[test]
fn editing_a_depfile_only_header_rebuilds() {
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    fs::write(d.join("build.ninja"), MANIFEST).unwrap();
    fs::write(d.join("foo.c"), "source\n").unwrap();
    fs::write(d.join("foo.h"), "header v1\n").unwrap();

    rninja(d);
    assert_eq!(compiles(d), 1);

    let out = rninja(d);
    assert_eq!(compiles(d), 1, "nothing changed, nothing to rebuild");
    assert!(String::from_utf8_lossy(&out.stdout).contains("no work to do"));

    fs::write(d.join("foo.h"), "header v2\n").unwrap();
    touch_after_output(d, &d.join("foo.h"));
    rninja(d);
    assert_eq!(compiles(d), 2, "the edited header must trigger a rebuild");
    assert_eq!(
        fs::read_to_string(d.join("foo.o")).unwrap(),
        "source\nheader v2\n"
    );
}

#[test]
fn missing_depfile_rebuilds() {
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    fs::write(d.join("build.ninja"), MANIFEST).unwrap();
    fs::write(d.join("foo.c"), "source\n").unwrap();
    fs::write(d.join("foo.h"), "header\n").unwrap();

    rninja(d);
    assert_eq!(compiles(d), 1);

    fs::remove_file(d.join("foo.o.d")).unwrap();
    rninja(d);
    assert_eq!(
        compiles(d),
        2,
        "unknown dependencies mean the edge is dirty"
    );
}
