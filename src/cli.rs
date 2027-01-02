use clap::Parser;

use crate::graph::{DupeEdgeAction, GraphOptions};

/// rninja - a drop-in replacement for Ninja with caching
#[derive(Parser, Debug)]
#[command(name = "rninja", version, about)]
pub struct Cli {
    /// Change to DIR before doing anything else
    #[arg(short = 'C', long = "dir", value_name = "DIR")]
    pub dir: Option<std::path::PathBuf>,

    /// Specify input build file [default: build.ninja]
    #[arg(short = 'f', long = "file", value_name = "FILE")]
    pub file: Option<String>,

    /// Run N jobs in parallel (0 means infinity) [default: CPU count]
    #[arg(short = 'j', long = "jobs", value_name = "N")]
    pub jobs: Option<usize>,

    /// Keep going until N jobs fail (0 means infinity) [default: 1]
    #[arg(
        short = 'k',
        long = "keep-going",
        value_name = "N",
        default_value = "1"
    )]
    pub keep_going: usize,

    /// Do not start new jobs if the load average is greater than N
    #[arg(short = 'l', long = "load-average", value_name = "N")]
    pub load_average: Option<f64>,

    /// Dry run (don't run commands but act like they succeeded)
    #[arg(short = 'n', long = "dry-run")]
    pub dry_run: bool,

    /// Show all command lines while building
    #[arg(short = 'v', long = "verbose")]
    pub verbose: bool,

    /// Debugging mode, can be repeated (see -d list for modes)
    #[arg(short = 'd', long = "debug", value_name = "MODE")]
    pub debug: Vec<String>,

    /// Run a subtool (use -t list to list subtools)
    #[arg(short = 't', long = "tool", value_name = "TOOL")]
    pub tool: Option<String>,

    /// Include generator outputs when running the clean tool.
    #[arg(short = 'g', requires = "tool", hide = true)]
    pub clean_generators: bool,

    /// Adjust warnings, can be repeated (use -w list to list flags)
    #[arg(short = 'w', value_name = "FLAG")]
    pub warnings: Vec<String>,

    /// Write Chrome trace output to FILE
    #[arg(long = "trace", value_name = "FILE")]
    pub trace: Option<String>,

    /// Output in JSON format for machine consumption (AI agents, scripts)
    #[arg(long = "json", alias = "machine")]
    pub json: bool,

    /// Disable daemon mode (run in single-shot mode)
    #[arg(long = "no-daemon")]
    pub no_daemon: bool,

    /// Custom daemon socket path
    #[arg(long = "daemon-socket", value_name = "PATH")]
    pub daemon_socket: Option<std::path::PathBuf>,

    /// Targets to build
    #[arg(trailing_var_arg = true)]
    pub targets: Vec<String>,
}

/// Debug modes accepted by `-d`, with the description `-d list` prints.
pub const DEBUG_MODES: &[(&str, &str)] = &[
    ("stats", "print operation counts/timing info"),
    ("explain", "explain what caused a command to execute"),
    (
        "keepdepfile",
        "don't delete depfiles after they're read (rninja always keeps them)",
    ),
];

/// What the `-d` flags ask for, once checked.
#[derive(Debug, PartialEq, Eq)]
pub enum DebugRequest {
    /// Build with the given modes enabled.
    Run,
    /// `-d list`: print the modes and exit.
    List,
}

/// The text `rninja -d list` prints, in Ninja's format.
pub fn debug_modes_list() -> String {
    let mut text = String::from("debugging modes:\n");
    for (mode, description) in DEBUG_MODES {
        text.push_str(&format!("  {:<12} {}\n", mode, description));
    }
    text.push_str("multiple modes can be enabled via -d FOO -d BAR\n");
    text
}

impl Cli {
    /// Check the `-d` modes: `list` asks for the list, and any mode not in
    /// [`DEBUG_MODES`] is an error with Ninja's message.
    pub fn debug_request(&self) -> Result<DebugRequest, String> {
        let mut request = DebugRequest::Run;
        for mode in &self.debug {
            if mode == "list" {
                request = DebugRequest::List;
            } else if !DEBUG_MODES.iter().any(|(known, _)| known == mode) {
                return Err(format!("unknown debug setting '{}'", mode));
            }
        }
        Ok(request)
    }
}

/// Warning flags accepted by `-w`, with the description `-w list` prints.
pub const WARNING_FLAGS: &[(&str, &str)] = &[
    ("dupbuild={err,warn}", "multiple build lines for one target"),
    ("phonycycle=err", "phony build statement references itself"),
];

/// The text `rninja -w list` prints, in Ninja's format.
pub fn warning_flags_list() -> String {
    let mut text = String::from("warning flags:\n");
    for (flag, description) in WARNING_FLAGS {
        text.push_str(&format!("  {:<20} {}\n", flag, description));
    }
    text
}

/// What the `-w` flags ask for, once checked.
#[derive(Debug, PartialEq, Eq)]
pub enum WarningRequest {
    /// Load the manifest with these options.
    Run(GraphOptions),
    /// `-w list`: print the flags and exit.
    List,
}

impl Cli {
    /// Check the `-w` flags in order, as Ninja does: `list` asks for the
    /// list, a later `dupbuild=` overrides an earlier one, and any other
    /// flag is an error naming it.
    pub fn warning_request(&self) -> Result<WarningRequest, String> {
        let mut options = GraphOptions::default();
        for flag in &self.warnings {
            match flag.as_str() {
                "list" => return Ok(WarningRequest::List),
                "dupbuild=err" => options.dupe_edge_action = DupeEdgeAction::Error,
                "dupbuild=warn" => options.dupe_edge_action = DupeEdgeAction::Warn,
                // rninja always reports a phony target that names itself as
                // a dependency cycle, which is what phonycycle=err asks for.
                "phonycycle=err" => {}
                "phonycycle=warn" => {
                    return Err("warning flag 'phonycycle=warn' is not supported: rninja \
                         always reports a phony target that names itself as a dependency cycle"
                        .to_string())
                }
                other => return Err(format!("unknown warning flag '{}'", other)),
            }
        }
        Ok(WarningRequest::Run(options))
    }

    fn debug_mode(&self, mode: &str) -> bool {
        self.debug.iter().any(|m| m == mode)
    }

    /// Check if explain mode is enabled via -d
    pub fn explain(&self) -> bool {
        self.debug_mode("explain")
    }

    /// Check if stats mode is enabled via -d
    pub fn stats(&self) -> bool {
        self.debug_mode("stats")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(args: &[&str]) -> Cli {
        Cli::try_parse_from(std::iter::once("rninja").chain(args.iter().copied())).unwrap()
    }

    #[test]
    fn debug_can_be_repeated() {
        let cli = parse(&["-d", "explain", "-d", "stats"]);
        assert_eq!(cli.debug, vec!["explain", "stats"]);
        assert!(cli.explain());
        assert!(cli.stats());
        assert_eq!(cli.debug_request(), Ok(DebugRequest::Run));
    }

    #[test]
    fn no_debug_mode_enables_nothing() {
        let cli = parse(&[]);
        assert!(!cli.explain());
        assert!(!cli.stats());
        assert_eq!(cli.debug_request(), Ok(DebugRequest::Run));
    }

    #[test]
    fn debug_list_is_a_request() {
        assert_eq!(
            parse(&["-d", "list"]).debug_request(),
            Ok(DebugRequest::List)
        );
        assert_eq!(
            parse(&["-d", "explain", "-d", "list"]).debug_request(),
            Ok(DebugRequest::List)
        );
    }

    #[test]
    fn debug_list_names_every_mode() {
        let list = debug_modes_list();
        assert!(list.starts_with("debugging modes:\n"));
        for (mode, _) in DEBUG_MODES {
            assert!(list.contains(&format!("  {:<12} ", mode)), "{mode}");
        }
        assert!(list.ends_with("multiple modes can be enabled via -d FOO -d BAR\n"));
    }

    #[test]
    fn unknown_debug_mode_is_an_error() {
        let cli = parse(&["-d", "explain", "-d", "explian"]);
        assert_eq!(
            cli.debug_request(),
            Err("unknown debug setting 'explian'".to_string())
        );
    }

    #[test]
    fn keepdepfile_is_accepted() {
        let cli = parse(&["-d", "keepdepfile"]);
        assert_eq!(cli.debug_request(), Ok(DebugRequest::Run));
    }

    fn run_with(action: DupeEdgeAction) -> Result<WarningRequest, String> {
        Ok(WarningRequest::Run(GraphOptions {
            dupe_edge_action: action,
        }))
    }

    #[test]
    fn no_warning_flag_keeps_dupbuild_err() {
        let cli = parse(&[]);
        assert!(cli.warnings.is_empty());
        assert_eq!(cli.warning_request(), run_with(DupeEdgeAction::Error));
    }

    #[test]
    fn dupbuild_flags_set_the_duplicate_edge_action() {
        assert_eq!(
            parse(&["-w", "dupbuild=warn"]).warning_request(),
            run_with(DupeEdgeAction::Warn)
        );
        assert_eq!(
            parse(&["-w", "dupbuild=err"]).warning_request(),
            run_with(DupeEdgeAction::Error)
        );
    }

    #[test]
    fn warning_flag_can_be_repeated_and_the_last_dupbuild_wins() {
        let cli = parse(&["-w", "dupbuild=warn", "-w", "phonycycle=err"]);
        assert_eq!(cli.warnings, vec!["dupbuild=warn", "phonycycle=err"]);
        assert_eq!(cli.warning_request(), run_with(DupeEdgeAction::Warn));

        let cli = parse(&["-w", "dupbuild=warn", "-w", "dupbuild=err"]);
        assert_eq!(cli.warning_request(), run_with(DupeEdgeAction::Error));
    }

    #[test]
    fn warning_flag_is_not_a_log_file_path() {
        // -w used to be "--log FILE"; the long form is gone.
        assert!(Cli::try_parse_from(["rninja", "--log", "build.log"]).is_err());
        assert_eq!(
            parse(&["-w", "build.log"]).warning_request(),
            Err("unknown warning flag 'build.log'".to_string())
        );
    }

    #[test]
    fn warning_list_is_a_request() {
        assert_eq!(
            parse(&["-w", "list"]).warning_request(),
            Ok(WarningRequest::List)
        );
        assert_eq!(
            parse(&["-w", "dupbuild=warn", "-w", "list"]).warning_request(),
            Ok(WarningRequest::List)
        );
    }

    #[test]
    fn warning_list_names_every_flag() {
        let list = warning_flags_list();
        assert!(list.starts_with("warning flags:\n"));
        for (flag, description) in WARNING_FLAGS {
            assert!(
                list.contains(&format!("  {:<20} {}\n", flag, description)),
                "{flag}"
            );
        }
        assert!(list.contains("dupbuild={err,warn}"));
        assert!(list.contains("phonycycle=err"));
    }

    #[test]
    fn unknown_warning_flag_is_an_error_naming_it() {
        let cli = parse(&["-w", "dupbuild=err", "-w", "dupbuld=warn"]);
        assert_eq!(
            cli.warning_request(),
            Err("unknown warning flag 'dupbuld=warn'".to_string())
        );
    }

    #[test]
    fn phonycycle_warn_is_rejected_by_name() {
        let err = parse(&["-w", "phonycycle=warn"])
            .warning_request()
            .unwrap_err();
        assert!(err.contains("'phonycycle=warn'"), "{err}");
    }
}
