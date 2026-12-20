use super::{Request, USAGE, parse};

fn args(text: &[&str]) -> impl Iterator<Item = std::ffi::OsString> {
    text.iter()
        .map(|s| std::ffi::OsString::from(*s))
        .collect::<Vec<_>>()
        .into_iter()
}

fn refused(text: &[&str]) -> String {
    match parse(args(text)) {
        Err(error) => error.reason,
        Ok(request) => panic!("{text:?} was accepted: {request:?}"),
    }
}

const TRACK: [&str; 14] = [
    "track",
    "app",
    "--name",
    "app",
    "--triple",
    "t",
    "--rustc",
    "r",
    "--build-conditions",
    "",
    "--commit",
    "h",
    "--cache-dir",
    "cache",
];

#[test]
fn each_command_takes_its_files_as_positional_arguments() {
    let Ok(Request::Show(show)) = parse(args(&["show", "target/release/app"])) else {
        panic!("show");
    };
    assert_eq!(show.file, std::path::Path::new("target/release/app"));
    assert_eq!(
        (show.display.options.top, show.display.options.top_increase),
        (20, 5)
    );
    let Ok(Request::Diff(diff)) = parse(args(&["diff", "old.json", "new", "-n", "0"])) else {
        panic!("diff");
    };
    assert_eq!(
        (diff.old.to_str(), diff.new.to_str()),
        (Some("old.json"), Some("new"))
    );
    assert_eq!(diff.display.options.top, 0);
    let Ok(Request::Track(track)) = parse(args(&TRACK)) else {
        panic!("track");
    };
    assert_eq!((track.commit.as_str(), track.record), ("h", true));
    assert!(track.base.is_none());
}

#[test]
fn the_number_of_files_is_checked() {
    assert_eq!(refused(&["show"]), "show takes <FILE> (0 given)");
    assert_eq!(refused(&["show", "a", "b"]), "show takes <FILE> (2 given)");
    assert_eq!(refused(&["diff", "a"]), "diff takes <OLD> <NEW> (1 given)");
}

#[test]
fn the_0_1_form_and_unknown_commands_are_usage_errors() {
    assert!(refused(&["--binary", "app"]).contains("moved to `mono-watch track <FILE>`"));
    assert_eq!(refused(&[]), "no command given");
    assert_eq!(
        refused(&["watch"]),
        "unknown command watch (expected show, diff or track)"
    );
    // The 0.1 names of track's options are not read as the new ones.
    let mut old = TRACK.to_vec();
    old[10] = "--head";
    assert_eq!(refused(&old), "unknown option --head");
    assert_eq!(
        refused(&["track", "app", "--json-out", "x"]),
        "unknown option --json-out"
    );
}

#[test]
fn options_belong_to_their_command() {
    assert_eq!(
        refused(&["show", "app", "--name", "x"]),
        "unknown option --name"
    );
    assert_eq!(
        refused(&["diff", "a", "b", "--pdb", "x"]),
        "unknown option --pdb"
    );
    let mut missing = TRACK.to_vec();
    missing.truncate(12);
    assert_eq!(refused(&missing), "--cache-dir is required");
}

#[test]
fn help_and_version_count_where_an_option_is_expected() {
    for text in [&["--help"][..], &["-h"], &["help"]] {
        assert!(matches!(parse(args(text)), Ok(Request::Help(USAGE))));
    }
    assert!(matches!(
        parse(args(&["show", "--help"])),
        Ok(Request::Help(super::SHOW_USAGE))
    ));
    assert!(matches!(
        parse(args(&["track", "-h"])),
        Ok(Request::Help(super::TRACK_USAGE))
    ));
    assert!(matches!(parse(args(&["diff", "-V"])), Ok(Request::Version)));
    // In the place of a value, `-h` is the value.
    let Ok(Request::Track(track)) = parse(args(&[&TRACK[..], &["--record-out=-h"]].concat()))
    else {
        panic!("track");
    };
    assert_eq!(
        track.record_out.as_deref(),
        Some(std::path::Path::new("-h"))
    );
}

#[test]
fn a_value_that_is_an_option_name_or_a_repeat_is_refused() {
    for option in ["--top", "-n", "--no-record", "-h", "--version"] {
        let mut text = TRACK.to_vec();
        text[3] = option;
        assert_eq!(
            refused(&text),
            format!("--name needs a value, not {option}")
        );
    }
    assert_eq!(
        refused(&["show", "a", "-n", "3", "--top", "4"]),
        "--top is given twice"
    );
    assert_eq!(refused(&["show", "a", "-n", "x"]), "not a number: x");
    assert_eq!(
        refused(&["show", "a", "--crate-attribution", "other"]),
        "--crate-attribution is type or trait, not other"
    );
    assert_eq!(
        refused(&[
            "show",
            "a",
            "--crate-attribution=type",
            "--crate-attribution=trait"
        ]),
        "--crate-attribution is given twice"
    );
    let mut twice = TRACK.to_vec();
    twice.extend(["--no-record", "--no-record"]);
    assert_eq!(refused(&twice), "--no-record is given twice");
    let mut valued = TRACK.to_vec();
    valued.push("--no-record=yes");
    assert_eq!(refused(&valued), "--no-record takes no value");
}

/// A value may start with `-` (`RUSTFLAGS` often do), and after `--` a file
/// may too.
#[test]
fn values_and_files_may_start_with_a_dash() {
    let mut text = TRACK.to_vec();
    text[9] = "--cfg tokio_unstable";
    let Ok(Request::Track(track)) = parse(args(&text)) else {
        panic!("track");
    };
    assert_eq!(track.build_conditions, "--cfg tokio_unstable");
    let Ok(Request::Show(show)) = parse(args(&["show", "--top=3", "--", "-app"])) else {
        panic!("show");
    };
    assert_eq!(
        (show.file.to_str(), show.display.options.top),
        (Some("-app"), 3)
    );
    let Ok(Request::Show(show)) = parse(args(&["show", "-"])) else {
        panic!("show");
    };
    assert_eq!(show.file.to_str(), Some("-"));
}

#[test]
fn own_crates_are_split_at_commas() {
    let Ok(Request::Show(show)) = parse(args(&["show", "a", "--own-crates", "my-app,,core_x"]))
    else {
        panic!("show");
    };
    assert_eq!(show.display.options.own_crates, ["my-app", "core_x"]);
}

#[test]
fn the_format_is_text_or_json() {
    use super::Format;
    let format = |text: &[&str]| match parse(args(text)) {
        Ok(Request::Show(show)) => show.display.format,
        other => panic!("{other:?}"),
    };
    assert_eq!(format(&["show", "a"]), Format::Text);
    assert_eq!(format(&["show", "a", "--format", "text"]), Format::Text);
    assert_eq!(format(&["show", "a", "--format=json"]), Format::Json);
    assert_eq!(
        refused(&["show", "a", "--format", "csv"]),
        "--format is text or json, not csv"
    );
}

#[test]
fn scope_std_crates_and_filter_are_read_and_checked() {
    let Ok(Request::Show(show)) = parse(args(&[
        "show",
        "a",
        "--scope",
        "own,other",
        "--std-crates",
        "rustc-demangle",
        "--filter",
        "^app::",
    ])) else {
        panic!("show");
    };
    let options = &show.display.options;
    assert!(options.scope.own && !options.scope.std && options.scope.other);
    assert_eq!(options.std_crates, ["rustc-demangle"]);
    assert_eq!(options.filter(), Some("^app::"));
    assert_eq!(
        refused(&["show", "a", "--scope", "own,deps"]),
        "--scope takes own, std and other, not deps"
    );
    assert_eq!(
        refused(&["show", "a", "--scope", ","]),
        "--scope needs at least one of own, std and other"
    );
    assert!(refused(&["show", "a", "--filter", "("]).starts_with("invalid --filter (: "));
}

#[test]
fn a_short_option_may_carry_its_value() {
    let Ok(Request::Show(show)) = parse(args(&["show", "a", "-n5"])) else {
        panic!("show");
    };
    assert_eq!(show.display.options.top, 5);
    assert!(matches!(
        parse(args(&["help", "diff"])),
        Ok(Request::Help(super::DIFF_USAGE))
    ));
}
