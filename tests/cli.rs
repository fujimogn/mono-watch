//! The command line itself: help, version, exit statuses, and arguments that
//! are refused.

use std::process::{Command, Output};

fn run(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_mono-watch"))
        .args(args)
        .output()
        .expect("run mono-watch")
}

#[test]
fn help_prints_the_usage_on_stdout_and_exits_0() {
    for args in [&["--help"][..], &["-h"], &["help"]] {
        let output = run(args);
        assert_eq!(output.status.code(), Some(0), "{args:?}");
        let stdout = String::from_utf8(output.stdout).unwrap();
        assert!(
            stdout.starts_with("usage: mono-watch <command>"),
            "{stdout}"
        );
        for command in ["show <FILE>", "diff <OLD> <NEW>", "track <FILE>"] {
            assert!(stdout.contains(command), "{stdout}");
        }
        assert!(output.stderr.is_empty(), "{args:?}");
    }
    let output = run(&["track", "--help"]);
    assert_eq!(output.status.code(), Some(0));
    let stdout = String::from_utf8(output.stdout).unwrap();
    assert!(
        stdout.starts_with("usage: mono-watch track <FILE>"),
        "{stdout}"
    );
    assert!(stdout.contains("--record-out"), "{stdout}");
}

#[test]
fn version_prints_the_name_and_version_and_exits_0() {
    for args in [&["--version"][..], &["-V"], &["show", "-V"]] {
        let output = run(args);
        assert_eq!(output.status.code(), Some(0), "{args:?}");
        assert_eq!(
            String::from_utf8(output.stdout).unwrap(),
            format!("mono-watch {}\n", env!("CARGO_PKG_VERSION"))
        );
        assert!(output.stderr.is_empty(), "{args:?}");
    }
}

/// A usage error is exit status 64, nothing on stdout, and the reason then
/// the usage of the command on stderr.
fn refused(args: &[&str], reason: &str, usage: &str) {
    let output = run(args);
    assert_eq!(output.status.code(), Some(64), "{args:?}");
    assert!(output.stdout.is_empty(), "{args:?}");
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert!(
        stderr.starts_with(&format!("mono-watch: {reason}\nusage: mono-watch {usage}")),
        "{args:?}: {stderr}"
    );
}

#[test]
fn usage_errors_exit_64_with_the_usage_of_the_command() {
    refused(&[], "no command given", "<command>");
    refused(
        &["--binary", "app", "--name", "app"],
        "expected a command (show, diff or track), not --binary; the 0.1 options moved to `mono-watch track <FILE>`",
        "<command>",
    );
    refused(&["show"], "show takes <FILE> (0 given)", "show <FILE>");
    refused(
        &["diff", "a", "b", "--top"],
        "--top needs a value",
        "diff <OLD> <NEW>",
    );
    refused(&["track", "app"], "--name is required", "track <FILE>");
}

#[test]
fn an_input_that_cannot_be_read_exits_2_with_one_line() {
    let dir = std::env::temp_dir().join(format!("mono-watch-cli-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let missing = dir.join("missing");
    let missing = missing.to_str().unwrap();
    for (args, what) in [
        (vec!["show", missing], missing.to_owned()),
        (vec!["diff", missing, missing], missing.to_owned()),
        (
            vec![
                "track",
                missing,
                "--name",
                "app",
                "--triple",
                "t",
                "--rustc",
                "r",
                "--build-conditions",
                "--cfg tokio_unstable",
                "--commit",
                "h",
                "--cache-dir",
                dir.to_str().unwrap(),
            ],
            "app".to_owned(),
        ),
    ] {
        let output = run(&args);
        assert_eq!(output.status.code(), Some(2), "{args:?}");
        assert!(output.stdout.is_empty());
        let stderr = String::from_utf8(output.stderr).unwrap();
        assert_eq!(stderr.lines().count(), 1, "{stderr}");
        assert!(
            stderr.starts_with(&format!("mono-watch: {what}: cannot read {missing}: ")),
            "{stderr}"
        );
    }
    std::fs::remove_dir_all(&dir).unwrap();
}
