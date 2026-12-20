use std::fs;
use std::path::Path;
use std::process::Command;

use mono_watch::{Conditions, ReadOptions, Record, analyze_file};
use serde_json::Value;

#[allow(dead_code)]
#[path = "../src/read/fixture.rs"]
mod fixture;

fn record(dir: &Path, owner: &str, commit: &str, size: usize) -> Record {
    fs::create_dir_all(dir).unwrap();
    let path = dir.join(commit);
    fs::write(
        &path,
        fixture::elf(size, &[(b"name_cannot_tell_owner::f", 0, 12, true, true)]),
    )
    .unwrap();
    let mut analysis = analyze_file(&path, &ReadOptions::default()).unwrap();
    analysis.groups[0].crate_name = owner.into();
    Record::new(
        Conditions::new("app", "target", "rustc", ""),
        commit,
        analysis,
    )
}

fn report(dir: &Path, args: &[&str]) -> Value {
    let output = Command::new(env!("CARGO_BIN_EXE_mono-watch"))
        .current_dir(dir)
        .args(args)
        .output()
        .unwrap();
    assert!(output.status.success(), "{:?}", output);
    serde_json::from_slice(&output.stdout).unwrap()
}

#[test]
fn earlier_records_keep_the_text_total_without_claiming_group_changes() {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("older-grouping");
    record(&dir, "before", "old", 32)
        .write_to(&dir.join("old.json"))
        .unwrap();
    record(&dir, "after", "new", 48)
        .with_current_grouping_rules()
        .write_to(&dir.join("new.json"))
        .unwrap();

    let json = report(&dir, &["diff", "old.json", "new.json", "--format", "json"]);
    assert_eq!(json["base"]["source"], "record");
    assert_eq!(json["base"]["grouping"], "unknown");
    assert_eq!(json["base"]["text_delta"], 16);
    assert!(json["changes"].is_null(), "{json}");

    let mut previous_rules: Value =
        serde_json::from_slice(&fs::read(dir.join("new.json")).unwrap()).unwrap();
    previous_rules["grouping_rules"] = 99.into();
    fs::write(dir.join("future.json"), previous_rules.to_string()).unwrap();
    let different = report(
        &dir,
        &["diff", "future.json", "new.json", "--format", "json"],
    );
    assert_eq!(different["base"]["grouping"], "differ");
    assert_eq!(different["base"]["text_delta"], 0);
    assert!(different["changes"].is_null());

    let files = report(&dir, &["diff", "old", "new", "--format", "json"]);
    assert_eq!(files["base"]["source"], "executable");
    assert_eq!(files["base"]["grouping"], "same");
}

#[test]
fn attribution_is_taken_from_each_analysis_even_when_bytes_do_not_change() {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("changed-attribution");
    for (commit, owner) in [("old", "before"), ("new", "after")] {
        record(&dir, owner, commit, 32)
            .with_current_grouping_rules()
            .write_to(&dir.join(format!("{commit}.json")))
            .unwrap();
    }
    let json = report(
        &dir,
        &[
            "diff",
            "old.json",
            "new.json",
            "--format",
            "json",
            "--own-crates",
            "after",
            "--scope",
            "own",
        ],
    );
    let change = &json["changes"][0];
    assert_eq!(change["before_crate"], "before");
    assert_eq!(change["after_crate"], "after");
    assert_eq!(change["crate"], "after");
    assert_eq!(change["delta"], 0);
}
