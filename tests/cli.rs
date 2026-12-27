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
        let defaults = mono_watch::RenderOptions::default();
        for (option, count) in [
            ("--top <", defaults.top),
            ("--top-increase <", defaults.top_increase),
        ] {
            let line = stdout.lines().find(|line| line.contains(option)).unwrap();
            assert!(
                line.contains(&format!("default {count}, 0 for all")),
                "{line}"
            );
        }
    }
    let output = run(&["help", "track"]);
    assert_eq!(output.status.code(), Some(0));
    let stdout = String::from_utf8(output.stdout).unwrap();
    assert!(
        stdout.starts_with("usage: mono-watch track <FILE>"),
        "{stdout}"
    );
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
fn json_format_help_explains_group_bytes_and_links_to_the_field_reference() {
    for args in [
        &["--help"][..],
        &["show", "--help"],
        &["diff", "--help"],
        &["track", "--help"],
    ] {
        let output = run(args);
        assert!(output.status.success(), "{args:?}");
        let stdout = String::from_utf8(output.stdout).unwrap();
        assert!(
            stdout.contains("groups[].bytes is the total across all copies"),
            "{stdout}"
        );
        assert!(
            stdout.contains("docs/reference.md#report-json-keys"),
            "{stdout}"
        );
    }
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

/// A usage error is exit status 2 (as Cargo and clap), nothing on stdout,
/// and on stderr the reason and where to read more.
fn refused(args: &[&str], reason: &str) {
    let output = run(args);
    assert_eq!(output.status.code(), Some(2), "{args:?}");
    assert!(output.stdout.is_empty(), "{args:?}");
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert_eq!(
        stderr,
        format!("mono-watch: {reason}\n\nFor more information, try '--help'.\n"),
        "{args:?}"
    );
}

#[test]
fn usage_errors_exit_2_and_point_to_help() {
    refused(&[], "no command given");
    refused(
        &["--binary", "app", "--name", "app"],
        "expected a command (show, diff or track), not --binary; the 0.1 options moved to `mono-watch track <FILE>`",
    );
    refused(&["show"], "show takes <FILE> (0 given)");
    refused(&["diff", "a", "b", "--top"], "--top needs a value");
    refused(&["track", "app"], "--name is required");
    refused(
        &["help", "watch"],
        "unknown command watch (expected show, diff or track)",
    );
}

#[test]
fn command_errors_preserve_the_order_of_argument_checks() {
    refused(
        &["track", "app", "extra", "--top", "bad"],
        "track takes <FILE> (2 given)",
    );
    refused(
        &["diff", "-", "-", "--top", "bad"],
        "diff can read only one record from stdin",
    );
    refused(&["track", "app", "--top", "bad"], "not a number: bad");
    refused(
        &["track", "app", "--name=", "--top", "bad"],
        "--name must not be empty",
    );
}

#[test]
fn an_input_that_cannot_be_read_exits_1_with_one_line() {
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
        assert_eq!(output.status.code(), Some(1), "{args:?}");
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

#[test]
fn scope_own_without_own_crates_notes_why_nothing_is_listed() {
    let output = run(&["show", env!("CARGO_BIN_EXE_mono-watch"), "--scope", "own"]);
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert!(
        stderr.contains("mono-watch: note: --scope own lists nothing without --own-crates\n"),
        "{stderr}"
    );
}

#[test]
fn closed_stdout_is_quiet_for_help_version_and_reports() {
    let binary = env!("CARGO_BIN_EXE_mono-watch");
    for args in [
        &["--help"][..],
        &["--version"],
        &["show", binary, "--top", "100"],
        &["show", binary, "--format", "json"],
    ] {
        let (reader, writer) = std::io::pipe().expect("create stdout pipe");
        drop(reader);
        let output = Command::new(binary)
            .args(args)
            .stdout(writer)
            .output()
            .expect("run with closed stdout");
        assert_eq!(output.status.code(), Some(0), "{args:?}: {output:?}");
        assert!(output.stderr.is_empty(), "{args:?}: {output:?}");
    }
}

#[cfg(target_os = "linux")]
#[test]
fn another_stdout_write_error_is_reported_as_failure() {
    let binary = env!("CARGO_BIN_EXE_mono-watch");
    let full = std::fs::File::options()
        .write(true)
        .open("/dev/full")
        .expect("open full stdout sink");
    let output = Command::new(binary)
        .arg("--version")
        .stdout(full)
        .output()
        .expect("run with full stdout");
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert!(
        stderr.starts_with("mono-watch: cannot write stdout: "),
        "{stderr}"
    );
    assert_eq!(stderr.lines().count(), 1, "{stderr}");
}

#[cfg(target_os = "linux")]
#[test]
fn non_utf8_paths_reach_file_analysis_instead_of_panicking() {
    use std::os::unix::ffi::OsStrExt as _;
    let binary = env!("CARGO_BIN_EXE_mono-watch");
    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("non-utf8");
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join(std::ffi::OsStr::from_bytes(b"app-\xff"));
    std::fs::copy(binary, &file).unwrap();
    let output = Command::new(binary)
        .arg("show")
        .arg(file)
        .output()
        .expect("run with a non-UTF-8 filename");
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    assert!(output.stdout.starts_with(b"mono-watch: app-"));
}

#[test]
fn track_rejects_empty_record_identity_arguments() {
    for (name, commit, base, rejected) in [
        ("", "h", "b", "name"),
        ("app", "", "b", "commit"),
        ("app", "h", "", "base"),
    ] {
        refused(
            &[
                "track",
                "app",
                "--name",
                name,
                "--commit",
                commit,
                "--base",
                base,
                "--triple",
                "target",
                "--rustc",
                "rustc",
                "--build-conditions",
                "",
                "--cache-dir",
                "records",
            ],
            &format!("--{rejected} must not be empty"),
        );
    }
}

#[cfg(unix)]
#[test]
fn a_missing_non_utf8_path_is_an_input_error() {
    use std::os::unix::ffi::OsStrExt as _;
    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("missing-non-utf8");
    let missing = dir.join(std::ffi::OsStr::from_bytes(b"missing-\xff"));
    let output = Command::new(env!("CARGO_BIN_EXE_mono-watch"))
        .arg("show")
        .arg(missing)
        .output()
        .expect("run with a non-UTF-8 path argument");
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    assert!(output.stdout.is_empty(), "{output:?}");
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert!(stderr.starts_with("mono-watch: "), "{stderr}");
    assert!(stderr.contains("cannot read"), "{stderr}");
    assert_eq!(stderr.lines().count(), 1, "{stderr}");
}
