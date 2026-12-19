//! The command line itself: help, version, and arguments that are refused.

use std::process::{Command, Output};

fn run(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_mono-watch"))
        .args(args)
        .output()
        .expect("run mono-watch")
}

const REQUIRED: [&str; 14] = [
    "--binary",
    "app",
    "--name",
    "app",
    "--triple",
    "t",
    "--rustc",
    "r",
    "--build-conditions",
    "",
    "--head",
    "h",
    "--cache-dir",
    "cache",
];

#[test]
fn help_prints_the_usage_on_stdout_and_exits_0() {
    for flag in ["--help", "-h"] {
        let output = run(&[flag]);
        assert_eq!(output.status.code(), Some(0), "{flag}");
        let stdout = String::from_utf8(output.stdout).unwrap();
        assert!(stdout.starts_with("usage: mono-watch "), "{stdout}");
        assert!(stdout.contains("--json-out"), "{stdout}");
        assert!(output.stderr.is_empty(), "{flag}");
    }
}

#[test]
fn version_prints_the_name_and_version_and_exits_0() {
    for flag in ["--version", "-V"] {
        let output = run(&[flag]);
        assert_eq!(output.status.code(), Some(0), "{flag}");
        assert_eq!(
            String::from_utf8(output.stdout).unwrap(),
            format!("mono-watch {}\n", env!("CARGO_PKG_VERSION"))
        );
        assert!(output.stderr.is_empty(), "{flag}");
    }
}

fn refused(args: &[&str], reason: &str) {
    let output = run(args);
    assert_eq!(output.status.code(), Some(64), "{args:?}");
    assert!(output.stdout.is_empty(), "{args:?}");
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert!(
        stderr.starts_with(&format!("mono-watch: {reason}\n")),
        "{args:?}: {stderr}"
    );
}

#[test]
fn a_repeated_option_is_a_usage_error() {
    let mut args = REQUIRED.to_vec();
    args.extend(["--name", "other"]);
    refused(&args, "--name is given twice");
    let mut args = REQUIRED.to_vec();
    args.extend(["--no-record", "--no-record"]);
    refused(&args, "--no-record is given twice");
}

#[test]
fn a_value_that_is_an_option_name_is_a_usage_error() {
    // `--name --top 3` most likely lost the name; do not take `--top` as it.
    for option in ["--top", "--no-record", "-h", "--version"] {
        let mut args = REQUIRED.to_vec();
        args[3] = option;
        refused(&args, &format!("--name needs a value, not {option}"));
    }
}

/// A value may start with `--` (`RUSTFLAGS` often do); only a known option
/// name in the value position is refused.
#[test]
fn values_that_start_with_dashes_are_accepted() {
    let dir = tempfile_dir();
    let missing = dir.join("missing");
    let missing = missing.to_str().unwrap();
    let cache = dir.join("cache");
    let cache = cache.to_str().unwrap();
    for conditions in [
        vec!["--build-conditions", "--cfg tokio_unstable"],
        vec!["--build-conditions=--cfg tokio_unstable"],
    ] {
        let mut args = vec![
            "--binary",
            missing,
            "--name",
            "app",
            "--triple",
            "t",
            "--rustc",
            "r",
            "--head",
            "h",
            "--cache-dir",
            cache,
        ];
        args.extend(conditions.iter().copied());
        let output = run(&args);
        // Parsing passed: the run fails on the missing executable (exit 2).
        assert_eq!(output.status.code(), Some(2), "{args:?}");
        let stderr = String::from_utf8(output.stderr).unwrap();
        assert!(stderr.contains("cannot read"), "{stderr}");
    }
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_dash_h_in_the_value_position_is_a_value_not_help() {
    let mut args = REQUIRED.to_vec();
    args.extend(["--json-out=-h"]);
    // `-h` here is the value of --json-out, so the run goes on (and fails on
    // the missing executable), not printing the usage.
    let output = run(&args);
    assert_eq!(output.status.code(), Some(2));
    assert!(output.stdout.is_empty());
}

fn tempfile_dir() -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("mono-watch-cli-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}
