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
    match fs::remove_dir_all(&dir) {
        Ok(()) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => panic!("cannot clear {}: {error}", dir.display()),
    }
    let original = record(&dir, "before", "old", 32);
    let mut legacy: Value = serde_json::from_str(&original.to_json_string()).unwrap();
    legacy["schema"] = 1.into();
    legacy.as_object_mut().unwrap().remove("grouping_rules");
    fs::write(dir.join("old.json"), legacy.to_string()).unwrap();
    let cache = mono_watch::Cache::new(dir.join("cache"));
    let legacy_path = cache.path(&original.conditions, &original.commit);
    fs::create_dir_all(legacy_path.parent().unwrap()).unwrap();
    fs::write(&legacy_path, legacy.to_string()).unwrap();
    record(&dir, "after", "new", 48)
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

    let track = || {
        report(
            &dir,
            &[
                "track",
                "new",
                "--name",
                "app",
                "--triple",
                "target",
                "--rustc",
                "rustc",
                "--build-conditions",
                "",
                "--commit",
                "new",
                "--base",
                "old",
                "--cache-dir",
                "cache",
                "--format",
                "json",
                "--no-record",
            ],
        )
    };
    let tracked = track();
    assert_eq!(tracked["base"]["status"], "found");
    assert_eq!(tracked["base"]["grouping"], "unknown");
    assert_eq!(tracked["base"]["text_delta"], 16);
    assert!(tracked["changes"].is_null());
    assert_eq!(fs::read_to_string(legacy_path).unwrap(), legacy.to_string());

    let mut upgraded = legacy;
    upgraded["schema"] = 2.into();
    upgraded["grouping_rules"] = 99.into();
    cache
        .store(&Record::from_json_str(&upgraded.to_string()).unwrap())
        .unwrap();
    let tracked = track();
    assert_eq!(tracked["base"]["status"], "found");
    assert_eq!(tracked["base"]["grouping"], "differ");
    assert_eq!(tracked["base"]["text_delta"], 16);
    assert!(tracked["changes"].is_null());

    let files = report(&dir, &["diff", "old", "new", "--format", "json"]);
    assert_eq!(files["base"]["source"], "executable");
    assert_eq!(files["base"]["grouping"], "same");
}

#[test]
fn attribution_is_taken_from_each_analysis_even_when_bytes_do_not_change() {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("changed-attribution");
    for (commit, owner) in [("old", "before"), ("new", "after")] {
        let mut measured = record(&dir, owner, commit, 32);
        let mut second = measured.analysis.groups[0].clone();
        second.key.push_str("_another");
        second.bytes = 0;
        measured.analysis.groups.push(second);
        measured
            .write_to(&dir.join(format!("{commit}.json")))
            .unwrap();
    }
    let text = Command::new(env!("CARGO_BIN_EXE_mono-watch"))
        .current_dir(&dir)
        .args(["diff", "old.json", "new.json", "--top-increase", "1"])
        .output()
        .unwrap();
    assert!(text.status.success(), "{text:?}");
    let text = String::from_utf8(text.stdout).unwrap();
    assert_eq!(text.matches("crate changed:").count(), 1, "{text}");
    assert!(text.contains("1 more crate changes omitted"), "{text}");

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

#[test]
fn closure_note_explains_why_legacy_and_numbered_keys_can_differ() {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("mixed-closure-keys");
    for (commit, symbol) in [
        ("legacy", b"app::f::{closure}".as_slice()),
        ("numbered", b"app::f::{closure#0}".as_slice()),
    ] {
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            dir.join(commit),
            fixture::elf(32, &[(symbol, 0, 12, true, true)]),
        )
        .unwrap();
    }
    let output = Command::new(env!("CARGO_BIN_EXE_mono-watch"))
        .current_dir(&dir)
        .args(["diff", "legacy", "numbered", "--format", "json"])
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    let message = String::from_utf8(output.stderr).unwrap();
    assert!(
        message.contains("legacy Rust symbols may omit ordinals"),
        "{message}"
    );
    assert!(message.contains("comparable symbol names"), "{message}");
}
