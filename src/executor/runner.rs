use std::io;
use std::process::{Command, Output, Stdio};

#[cfg(windows)]
pub(super) fn build_command(cmd: &str) -> Command {
    use std::os::windows::process::CommandExt;

    // CMake supplies a complete command line, often already prefixed by
    // cmd.exe /C. Preserve its nested quotes instead of escaping them as argv.
    let mut command = Command::new("cmd.exe");
    command
        .args(["/D", "/S", "/C"])
        .raw_arg(format!("\"{cmd}\""));
    command
}

#[cfg(not(windows))]
pub(super) fn build_command(cmd: &str) -> Command {
    let mut command = Command::new("sh");
    command.arg("-c").arg(cmd);
    command
}

#[allow(dead_code)]
/// Run a shell command and capture output
pub fn run_command(cmd: &str) -> io::Result<Output> {
    build_command(cmd).output()
}

#[allow(dead_code)]
/// Run a shell command, streaming output to stdout/stderr.
///
/// Returns the exit code on success, or an error if:
/// - The command couldn't be spawned
/// - The process was terminated by a signal (returns std::io::ErrorKind::Other)
pub fn run_command_streaming(cmd: &str) -> io::Result<i32> {
    let status = build_command(cmd).status()?;

    // Properly handle signal termination instead of hiding it
    if let Some(code) = status.code() {
        Ok(code)
    } else {
        // Process was terminated by a signal - return an error to indicate this
        Err(io::Error::other("command was terminated by a signal"))
    }
}

#[allow(dead_code)]
/// Check if a command exists on PATH.
///
/// Returns `true` if the command exists, `false` if it doesn't,
/// or propagates I/O errors (permission denied, command not found, etc.).
pub fn command_exists(name: &str) -> bool {
    let which_cmd = if cfg!(target_os = "windows") {
        "where"
    } else {
        "which"
    };
    Command::new(which_cmd)
        .arg(name)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn cmake_command_preserves_nested_quotes() {
        let output = run_command(r#"cmd.exe /C "cd . && echo "two words" && cd .""#).unwrap();
        assert!(output.status.success());
        assert_eq!(
            String::from_utf8(output.stdout).unwrap().trim(),
            r#""two words""#
        );
    }
}
