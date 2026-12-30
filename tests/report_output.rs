//! CLI output across commands, base availability, formats and filters.
//! For an intentional change, capture the same cases on the approved binary and review the fixture diff.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

use mono_watch::{Cache, Conditions, ReadOptions, Record, analyze_file};
use serde_json::{Value, json};

#[allow(dead_code)] // Use the ELF builder, not the Mach-O builder.
#[path = "../src/read/fixture.rs"]
mod fixture;

const BASE: &str = "base01234567";
const HEAD: &str = "head01234567";

struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Self {
        static NEXT_ID: AtomicUsize = AtomicUsize::new(0);
        let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!(
            "report-output-{}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
            NEXT_ID.fetch_add(1, Ordering::Relaxed),
        ));
        fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn write_inputs(dir: &Path) {
    let old = fixture::elf(
        240,
        &[
            (b"app::grow::<u8>", 0, 20, true, true),
            (b"app::grow::<u32>", 24, 20, true, true),
            (b"app::gone", 48, 10, true, true),
            (b"app::run::{closure}", 64, 12, true, true),
            (b"core::logic", 80, 24, true, true),
            (b"dep::unchanged", 108, 12, true, true),
        ],
    );
    let new = fixture::elf(
        320,
        &[
            (b"app::grow::<u8>", 0, 30, true, true),
            (b"app::grow::<u32>", 32, 35, true, true),
            (b"app::new", 72, 15, true, true),
            (b"app::run::{closure#0}", 88, 15, true, true),
            (b"core::logic", 104, 20, true, true),
            (b"dep::unchanged", 128, 12, true, true),
        ],
    );
    fs::write(dir.join("old.elf"), old).unwrap();
    fs::write(dir.join("app"), new).unwrap();

    let conditions = Conditions::new("app", "x86_64-unknown-linux-gnu", "rustc 1.89.0", "release");
    let old = analyze_file(&dir.join("old.elf"), &ReadOptions::default()).unwrap();
    let new = analyze_file(&dir.join("app"), &ReadOptions::default()).unwrap();
    let base = Record::new(conditions.clone(), BASE, old.clone());
    base.write_to(&dir.join("old.json")).unwrap();
    let other = Record::new(
        Conditions::new("app", "aarch64-unknown-linux-gnu", "rustc 1.88.0", "debug"),
        BASE,
        old,
    );
    let mut other: Value = serde_json::from_str(&other.to_json_string()).unwrap();
    other["schema"] = 1.into();
    other.as_object_mut().unwrap().remove("grouping_rules");
    fs::write(dir.join("other.json"), other.to_string()).unwrap();
    Record::new(conditions.clone(), HEAD, new)
        .write_to(&dir.join("new.json"))
        .unwrap();

    Cache::new(dir.join("found")).store(&base).unwrap();
    let corrupt = Cache::new(dir.join("unreadable")).path(&conditions, BASE);
    fs::create_dir_all(corrupt.parent().unwrap()).unwrap();
    fs::write(corrupt, br#"{"schema":99}"#).unwrap();
}

fn capture(binary: &str, dir: &Path, args: &[&str]) -> Value {
    let output = Command::new(binary)
        .current_dir(dir)
        .args(args)
        .output()
        .expect("run mono-watch");
    json!({
        "exit": output.status.code().expect("mono-watch exited normally"),
        "stdout": String::from_utf8(output.stdout).expect("UTF-8 stdout"),
        "stderr": String::from_utf8(output.stderr).expect("UTF-8 stderr"),
    })
}

fn report_cases(binary: &str, dir: &Path) -> BTreeMap<String, Value> {
    let track = [
        "track",
        "app",
        "--name",
        "app",
        "--triple",
        "x86_64-unknown-linux-gnu",
        "--rustc",
        "rustc 1.89.0",
        "--build-conditions",
        "release",
        "--commit",
        HEAD,
        "--no-record",
    ];
    let mut cases = BTreeMap::new();
    for (case, input) in [
        ("show", vec!["show", "app"]),
        (
            "none",
            [track.as_slice(), &["--cache-dir", "missing"]].concat(),
        ),
        (
            "missing",
            [
                track.as_slice(),
                &["--base", BASE, "--cache-dir", "missing"],
            ]
            .concat(),
        ),
        (
            "unreadable",
            [
                track.as_slice(),
                &["--base", BASE, "--cache-dir", "unreadable"],
            ]
            .concat(),
        ),
        (
            "found",
            [track.as_slice(), &["--base", BASE, "--cache-dir", "found"]].concat(),
        ),
        ("same", vec!["diff", "old.json", "new.json"]),
        ("differ", vec!["diff", "other.json", "new.json"]),
        ("unknown", vec!["diff", "old.elf", "new.json"]),
    ] {
        for format in ["text", "json"] {
            for filtered in [false, true] {
                for own in [false, true] {
                    let mut args = input.clone();
                    args.extend(["--format", format]);
                    if filtered {
                        args.extend(["--scope", "own", "--filter", "^app::"]);
                    }
                    if own {
                        args.extend(["--own-crates", "app"]);
                    }
                    let name = format!("{case}/{format}/filter={filtered}/own={own}");
                    cases.insert(name, capture(binary, dir, &args));
                }
            }
        }
    }
    cases
}

#[test]
fn cli_reports_match_the_reviewed_outputs_byte_for_byte() {
    let scratch = Scratch::new();
    write_inputs(&scratch.0);
    let actual = report_cases(env!("CARGO_BIN_EXE_mono-watch"), &scratch.0);
    let expected: BTreeMap<String, Value> =
        serde_json::from_str(include_str!("fixtures/report-0.3.json")).unwrap();
    let released: BTreeMap<String, Value> =
        serde_json::from_str(include_str!("fixtures/report-0.2.1.json")).unwrap();
    assert_eq!(actual.len(), expected.len(), "number of report cases");
    for (name, output) in actual {
        assert_eq!(Some(&output), expected.get(&name), "CLI report {name}");
        let old = &released[&name];
        assert_eq!(old["exit"], output["exit"], "{name}");
        if name.contains("/json/") {
            let json = |out: &Value| -> Value {
                serde_json::from_str(out["stdout"].as_str().unwrap()).unwrap()
            };
            let (before, after) = (json(old), json(&output));
            for field in ["breakdown", "groups", "filter"] {
                assert_eq!(before[field], after[field], "{name}: {field}");
            }
            assert_eq!(
                before["base"]["text_delta"], after["base"]["text_delta"],
                "{name}"
            );
        }
    }
}

#[test]
fn track_reports_write_failures_without_changing_json_stdout() {
    let scratch = Scratch::new();
    write_inputs(&scratch.0);
    fs::write(scratch.0.join("blocked"), b"a file, not a directory").unwrap();
    let output = capture(
        env!("CARGO_BIN_EXE_mono-watch"),
        &scratch.0,
        &[
            "track",
            "app",
            "--name",
            "app",
            "--triple",
            "x86_64-unknown-linux-gnu",
            "--rustc",
            "rustc 1.89.0",
            "--build-conditions",
            "release",
            "--commit",
            HEAD,
            "--cache-dir",
            "cache",
            "--record-out",
            "blocked/record.json",
            "--format",
            "json",
        ],
    );
    assert_eq!(output["exit"], 0);
    let report: Value = serde_json::from_str(output["stdout"].as_str().unwrap()).unwrap();
    assert_eq!(report["format"], "mono-watch-report");
    let notes = output["stderr"].as_str().unwrap();
    assert_eq!(notes.lines().count(), 1, "{notes}");
    assert!(
        notes.starts_with("mono-watch: note: record not written: "),
        "{notes}"
    );
}

#[test]
fn track_rejects_record_output_at_the_input_path() {
    let scratch = Scratch::new();
    write_inputs(&scratch.0);
    assert_track_rejects_record_target(&scratch.0, "./app");
}

#[cfg(unix)]
#[test]
fn track_rejects_record_output_at_an_alias_of_the_input() {
    use std::os::unix::fs::symlink;

    let scratch = Scratch::new();
    write_inputs(&scratch.0);
    fs::hard_link(scratch.0.join("app"), scratch.0.join("hard-link")).unwrap();
    symlink("app", scratch.0.join("symlink")).unwrap();
    for alias in ["hard-link", "symlink"] {
        assert_track_rejects_record_target(&scratch.0, alias);
    }
}

#[test]
fn track_checks_the_cache_destination_before_writing_either_record() {
    let scratch = Scratch::new();
    write_inputs(&scratch.0);
    let cache = Cache::new(scratch.0.join("cache"));
    let conditions = Conditions::new("app", "x86_64-unknown-linux-gnu", "rustc 1.89.0", "release");
    let input = cache.record_path(&conditions, HEAD);
    fs::create_dir_all(input.parent().unwrap()).unwrap();
    let bytes = fs::read(scratch.0.join("app")).unwrap();
    fs::write(&input, &bytes).unwrap();
    let output = capture(
        env!("CARGO_BIN_EXE_mono-watch"),
        &scratch.0,
        &[
            "track",
            input.to_str().unwrap(),
            "--name",
            "app",
            "--triple",
            "x86_64-unknown-linux-gnu",
            "--rustc",
            "rustc 1.89.0",
            "--build-conditions",
            "release",
            "--commit",
            HEAD,
            "--cache-dir",
            "cache",
            "--record-out",
            "record.json",
        ],
    );
    assert_eq!(output["exit"], 1, "{output}");
    assert!(
        output["stderr"]
            .as_str()
            .unwrap()
            .contains("input executable"),
        "{output}"
    );
    assert_eq!(fs::read(input).unwrap(), bytes);
    assert!(!scratch.0.join("record.json").exists());
}

fn assert_track_rejects_record_target(dir: &Path, output_path: &str) {
    let input = dir.join("app");
    let before = fs::read(&input).unwrap();
    let output = capture(
        env!("CARGO_BIN_EXE_mono-watch"),
        dir,
        &[
            "track",
            "app",
            "--name",
            "app",
            "--triple",
            "x86_64-unknown-linux-gnu",
            "--rustc",
            "rustc 1.89.0",
            "--build-conditions",
            "release",
            "--commit",
            HEAD,
            "--cache-dir",
            "cache",
            "--record-out",
            output_path,
        ],
    );
    assert!(fs::read(input).unwrap() == before, "the input changed");
    assert!(
        fs::read(dir.join(output_path)).unwrap() == before,
        "the alias changed"
    );
    assert!(!dir.join("cache").exists(), "an output was written");
    assert_eq!(output["exit"], 1, "{output}");
    assert!(
        output["stderr"]
            .as_str()
            .unwrap()
            .contains("input executable"),
        "{output}"
    );
}
