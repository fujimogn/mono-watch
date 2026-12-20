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
    let trait_view = report(
        &dir,
        &[
            "diff",
            "old.json",
            "new.json",
            "--format",
            "json",
            "--crate-attribution=trait",
        ],
    );
    assert_eq!(trait_view["base"], json["base"]);
    assert!(trait_view["changes"].is_null());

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

#[test]
fn explicit_attribution_labels_the_existing_report_schema() {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("attribution-mode");
    for (commit, filename) in [("base", "base.json"), ("head", "head.json")] {
        record(&dir, "app", commit, 32)
            .write_to(&dir.join(filename))
            .unwrap();
    }

    let args = ["diff", "base.json", "head.json", "--format", "json"];
    let default = report(&dir, &args);
    assert!(
        !default
            .as_object()
            .unwrap()
            .contains_key("crate_attribution")
    );
    for mode in ["type", "trait"] {
        let mut json = report(&dir, &[&args[..], &["--crate-attribution", mode]].concat());
        assert_eq!(
            json.as_object_mut()
                .unwrap()
                .remove("crate_attribution")
                .unwrap(),
            mode
        );
        assert!(
            json.as_object()
                .unwrap()
                .keys()
                .eq(default.as_object().unwrap().keys())
        );
        if mode == "type" {
            assert_eq!(json, default);
        }

        let attribution = if mode == "trait" {
            "  crate attribution: trait (? = unknown)"
        } else {
            "  crate attribution: type"
        };
        for (args, heading, baseline) in [
            (
                ["diff", "base.json", "head.json"].as_slice(),
                "mono-watch: app (target, rustc rustc)",
                "  base base",
            ),
            (
                ["show", "head"].as_slice(),
                "mono-watch: head",
                "  base: none",
            ),
        ] {
            let text = Command::new(env!("CARGO_BIN_EXE_mono-watch"))
                .current_dir(&dir)
                .args(args)
                .args(["--crate-attribution", mode])
                .output()
                .unwrap();
            assert!(text.status.success(), "{text:?}");
            let stdout = String::from_utf8(text.stdout).unwrap();
            assert!(
                stdout.starts_with(&format!("{heading}\n{attribution}\n{baseline}\n")),
                "{stdout}"
            );
        }
    }
}

#[test]
fn trait_attribution_uses_the_outer_trait_and_applies_to_both_sides() {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("trait-attribution");
    let serde_key = "<core::marker::PhantomData as serde_core::de::DeserializeSeed>::deserialize";
    let nested_key = "<<app::Type as inner::Trait>::Result as core::fmt::Display>::fmt";
    let arrow_key = "<fn(u8) -> app::T as dep::Tr>::run";
    let unknown_key = "<app::Type as Trait>::run";
    let removed_key = "<app::Type as serde_core::other::Trait>::removed";
    let same_key = "<app::Type as serde_core::other::Trait>::same";
    for (commit, owner, rows) in [
        (
            "base",
            "old_owner",
            [(serde_key, 12), (removed_key, 8), (same_key, 4)].as_slice(),
        ),
        (
            "head",
            "new_owner",
            [
                (serde_key, 24),
                (nested_key, 16),
                (arrow_key, 4),
                (unknown_key, 8),
                ("app::inherent", 4),
                ("<app::Type>::run", 4),
                ("app::m::<impl dep::Trait for app::Type>::legacy", 4),
                ("main", 4),
                (same_key, 4),
            ]
            .as_slice(),
        ),
    ] {
        let mut measured = record(&dir, owner, commit, 128);
        let template = measured.analysis.groups[0].clone();
        measured.analysis.groups = rows
            .iter()
            .map(|&(key, bytes)| {
                let mut group = template.clone();
                group.key = key.into();
                group.bytes = bytes;
                if key == arrow_key {
                    group.copies = 2;
                }
                group
            })
            .collect();
        measured.analysis.counted_bytes = rows.iter().map(|(_, bytes)| bytes).sum();
        measured
            .write_to(&dir.join(format!("{commit}.json")))
            .unwrap();
    }

    let flags = [
        "diff",
        "base.json",
        "head.json",
        "--format",
        "json",
        "--crate-attribution",
        "trait",
        "--own-crates",
        "serde_core,?",
    ];
    let json = report(&dir, &flags);
    let groups = json["groups"].as_array().unwrap();
    for (key, name, class) in [
        (serde_key, "serde_core", "own"),
        (nested_key, "std", "std"),
        (arrow_key, "dep", "other"),
        (unknown_key, "?", "other"),
        ("app::inherent", "new_owner", "other"),
        ("<app::Type>::run", "new_owner", "other"),
        (
            "app::m::<impl dep::Trait for app::Type>::legacy",
            "new_owner",
            "other",
        ),
        ("main", "?", "other"),
    ] {
        let group = groups.iter().find(|group| group["key"] == key).unwrap();
        assert_eq!(group["crate"], name, "{group}");
        assert_eq!(group["class"], class, "{group}");
    }
    assert_eq!(json["breakdown"]["own"], 28);
    assert_eq!(json["breakdown"]["std"], 16);

    let json = report(&dir, &[&flags[..], &["--scope", "own"]].concat());
    let changes = json["changes"].as_array().unwrap();
    assert_eq!(changes.len(), 2, "{changes:?}");
    let grown = changes
        .iter()
        .find(|change| change["key"] == serde_key)
        .unwrap();
    assert_eq!(grown["before_crate"], "serde_core");
    assert_eq!(grown["after_crate"], "serde_core");
    assert_eq!(grown["delta"], 12);
    let removed = changes
        .iter()
        .find(|change| change["key"] == removed_key)
        .unwrap();
    assert_eq!(removed["crate"], "serde_core");
    assert!(removed["after_crate"].is_null());
    assert_eq!(json["filter"]["shown"], 2);
    let text = Command::new(env!("CARGO_BIN_EXE_mono-watch"))
        .current_dir(&dir)
        .args([
            "diff",
            "base.json",
            "head.json",
            "--crate-attribution",
            "trait",
            "--top-increase",
            "0",
        ])
        .output()
        .unwrap();
    assert!(text.status.success());
    let text = String::from_utf8(text.stdout).unwrap();
    assert!(text.contains("[crate: serde_core]"), "{text}");
    assert!(text.contains("[crate: ?]"), "{text}");
    let (_, duplicates) = text
        .split_once(" duplicated (2+ copies, by total size)\n")
        .unwrap();
    assert!(
        duplicates
            .lines()
            .any(|line| line.ends_with(&format!("{arrow_key}  [crate: dep]"))),
        "{duplicates}"
    );
}

#[test]
fn trait_attribution_in_track_leaves_the_record_and_cache_unchanged() {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("track-trait-attribution");
    fs::create_dir_all(&dir).unwrap();
    let key = b"<core::marker::PhantomData as serde_core::de::DeserializeSeed>::deserialize";
    fs::write(
        dir.join("app"),
        fixture::elf(32, &[(key, 0, 12, true, true)]),
    )
    .unwrap();

    let args = [
        "track",
        "app",
        "--name",
        "app",
        "--triple",
        "target",
        "--rustc",
        "rustc",
        "--build-conditions",
        "",
        "--commit",
        "head",
        "--cache-dir",
        "cache",
        "--format",
        "json",
    ];
    let default = report(
        &dir,
        &[&args[..], &["--record-out", "default.json"]].concat(),
    );
    let trait_report = report(
        &dir,
        &[
            &args[..],
            &["--record-out", "trait.json", "--crate-attribution=trait"],
        ]
        .concat(),
    );
    assert_eq!(default["groups"][0]["crate"], "std");
    assert_eq!(trait_report["groups"][0]["crate"], "serde_core");
    let default_record = fs::read(dir.join("default.json")).unwrap();
    assert_eq!(default_record, fs::read(dir.join("trait.json")).unwrap());
    let stored = Record::from_json_str(std::str::from_utf8(&default_record).unwrap()).unwrap();
    let reference_cache = dir.join("reference-cache");
    let reference_path = mono_watch::Cache::new(&reference_cache)
        .store(&stored)
        .unwrap();
    let cached_path = dir
        .join("cache")
        .join(reference_path.strip_prefix(reference_cache).unwrap());
    assert_eq!(default_record, fs::read(cached_path).unwrap());

    let shown = report(
        &dir,
        &[
            "show",
            "app",
            "--format",
            "json",
            "--crate-attribution",
            "trait",
        ],
    );
    assert_eq!(shown["groups"], trait_report["groups"]);
}
