//! Builds a tiny program with the real rustc and checks that the tool sees
//! the two copies of a generic function, then records and compares it.

use std::path::Path;
use std::process::Command;

mod common;
use common::track_args;

const PROGRAM: &str = r#"
#[inline(never)]
fn widen<T: Copy + Into<u64>>(x: T) -> u64 { std::hint::black_box(x).into() * 3 }
fn main() { println!("{}", widen(1u8) + widen(2u32)); }
"#;

fn build(dir: &Path, name: &str, program: &str) -> std::path::PathBuf {
    // A Windows PDB names internal functions only with debug information.
    let debuginfo: &[&str] = if cfg!(windows) {
        &["-C", "debuginfo=line-tables-only"]
    } else {
        &[]
    };
    build_with(dir, name, program, debuginfo)
}

fn build_with(dir: &Path, name: &str, program: &str, extra: &[&str]) -> std::path::PathBuf {
    let source = dir.join(format!("{name}.rs"));
    std::fs::write(&source, program).expect("write source");
    let output = dir.join(name);
    let rustc = std::env::var("RUSTC").unwrap_or_else(|_| "rustc".to_owned());
    let status = Command::new(rustc)
        .args([
            "-O",
            "--edition",
            "2024",
            "--crate-name",
            "app",
            "-C",
            "codegen-units=1",
            "-o",
        ])
        .arg(&output)
        .arg(&source)
        .args(extra)
        .env_remove("RUSTFLAGS")
        .status()
        .expect("run rustc");
    assert!(status.success(), "rustc failed");
    output
}

fn tool(args: &[impl AsRef<std::ffi::OsStr>]) -> (bool, String, String) {
    let output = Command::new(env!("CARGO_BIN_EXE_mono-watch"))
        .args(args)
        .output()
        .expect("run mono-watch");
    (
        output.status.success(),
        String::from_utf8_lossy(&output.stdout).into_owned(),
        String::from_utf8_lossy(&output.stderr).into_owned(),
    )
}

fn scratch(name: &str) -> std::path::PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("scratch");
    dir
}

#[test]
fn a_generic_function_used_with_two_types_has_two_copies() {
    let dir = scratch("two-copies");
    let binary = build(&dir, "app", PROGRAM);
    let analysis =
        mono_watch::analyze_file(&binary, &mono_watch::ReadOptions::default()).expect("analyze");
    let widen = analysis
        .groups
        .iter()
        .find(|g| g.key.ends_with("::widen"))
        .expect("widen group");
    assert_eq!(widen.copies, 2);
    // On ELF a function's size is its st_size: nothing inside it, such as
    // an aarch64 mapping symbol, cuts it short.
    let data = std::fs::read(&binary).expect("read");
    let file = object::File::parse(&*data).expect("parse");
    if file.format() == object::BinaryFormat::Elf {
        use object::{Object as _, ObjectSymbol as _};
        let st_size: u64 = file
            .symbols()
            .filter(|s| s.name().is_ok_and(|n| n.contains("5widen")))
            .map(|s| s.size())
            .sum();
        assert_eq!(widen.bytes, st_size, "widen bytes and st_size");
    }
    let attributed: u64 = analysis.groups.iter().map(|g| g.bytes).sum();
    assert_eq!(
        attributed + analysis.unattributed_bytes(),
        analysis.text_bytes
    );
}

#[test]
fn records_are_compared_only_under_the_same_build_conditions() {
    let dir = scratch("compare");
    let cache = dir.join("cache");
    let base = build(&dir, "base", PROGRAM);
    let head = build(
        &dir,
        "head",
        &PROGRAM.replace("+ widen(2u32)", "+ widen(2u32) + widen(3u16)"),
    );
    let common = |binary: &Path, commit: &str, conditions: &str, base: Option<&str>| {
        let mut args = vec![
            "track".to_owned(),
            binary.display().to_string(),
            "--name".to_owned(),
            "app".to_owned(),
            "--triple".to_owned(),
            "t".to_owned(),
            "--rustc".to_owned(),
            "r".to_owned(),
            "--build-conditions".to_owned(),
            conditions.to_owned(),
            "--commit".to_owned(),
            commit.to_owned(),
            "--cache-dir".to_owned(),
            cache.display().to_string(),
        ];
        if let Some(base) = base {
            args.extend(["--base".to_owned(), base.to_owned()]);
        }
        let refs: Vec<&str> = args.iter().map(String::as_str).collect();
        tool(&refs)
    };
    let (ok, _, stderr) = common(&base, "aaaaaaaaaaaa", "rustflags=", None);
    assert!(ok, "{stderr}");
    let (ok, stdout, stderr) = common(&head, "bbbbbbbbbbbb", "rustflags=", Some("aaaaaaaaaaaa"));
    assert!(ok, "{stderr}");
    assert!(stdout.contains("  base aaaaaaaaa\n"), "{stdout}");
    assert!(stdout.contains("app::widen  copies 2→3"), "{stdout}");
    let (ok, stdout, _) = common(
        &head,
        "cccccccccccc",
        "rustflags=-Ctarget-cpu=native",
        Some("aaaaaaaaaaaa"),
    );
    assert!(ok);
    assert!(stdout.contains("  base: missing (aaaaaaaaa)\n"), "{stdout}");
    let base_analysis =
        mono_watch::analyze_file(&base, &mono_watch::ReadOptions::default()).expect("analyze base");
    let base_record = mono_watch::Record::new(
        mono_watch::Conditions::new("app", "t", "r", "rustflags="),
        "aaaaaaaaaaaa",
        base_analysis,
    );
    let base_record = mono_watch::Cache::new(&cache)
        .store(&base_record)
        .expect("locate base record");
    std::fs::write(&base_record, "{").expect("break the base record");
    let (ok, stdout, _) = common(&head, "dddddddddddd", "rustflags=", Some("aaaaaaaaaaaa"));
    assert!(ok);
    assert!(
        stdout.contains("  base: unreadable (aaaaaaaaa): "),
        "{stdout}"
    );
}

#[test]
fn a_stripped_executable_exits_1_with_one_line() {
    let dir = scratch("stripped");
    let binary = build(&dir, "app", PROGRAM);
    // Windows keeps the function symbols in the PDB, so losing it is the
    // stripped case there.
    if cfg!(windows) {
        std::fs::remove_file(binary.with_extension("pdb")).expect("remove the PDB");
    } else {
        let status = Command::new("strip")
            .arg(&binary)
            .status()
            .expect("run strip");
        assert!(status.success());
    }
    let (ok, stdout, stderr) = tool(&track_args(&binary, &dir.join("cache"), "h", "", &[]));
    assert!(!ok);
    assert!(stdout.is_empty());
    assert_eq!(stderr.lines().count(), 1, "{stderr}");
    let reason = if cfg!(windows) {
        "mono-watch: app: cannot find the PDB"
    } else {
        "mono-watch: app: no function symbols"
    };
    assert!(stderr.starts_with(reason), "{stderr}");
}

/// Runs the tool on a fresh build with `cache` as the cache directory and
/// checks that the report still comes out with a note about the record.
fn report_with_an_unwritable_cache(dir: &Path, cache: &Path) {
    let binary = build(dir, "app", PROGRAM);
    let (ok, stdout, stderr) = tool(&track_args(&binary, cache, "h", "", &[]));
    assert!(ok, "{stderr}");
    assert!(stdout.contains("duplicated (2+ copies"), "{stdout}");
    assert!(
        stdout.contains("record not saved: cannot create"),
        "{stdout}"
    );
}

#[cfg(unix)]
#[test]
fn an_unwritable_cache_still_gives_the_report_with_a_note() {
    use std::os::unix::fs::PermissionsExt;
    let dir = scratch("unwritable");
    let cache = dir.join("cache");
    std::fs::create_dir_all(&cache).expect("cache");
    std::fs::set_permissions(&cache, std::fs::Permissions::from_mode(0o555)).expect("chmod");
    let result = std::panic::catch_unwind(|| report_with_an_unwritable_cache(&dir, &cache));
    std::fs::set_permissions(&cache, std::fs::Permissions::from_mode(0o755)).expect("chmod back");
    if let Err(panic) = result {
        std::panic::resume_unwind(panic);
    }
}

/// A file at the cache path blocks writes on Windows regardless of how
/// records are laid out below it.
#[cfg(windows)]
#[test]
fn an_unwritable_cache_still_gives_the_report_with_a_note() {
    let dir = scratch("unwritable");
    let cache = dir.join("cache");
    std::fs::write(&cache, "").expect("block the cache directory");
    report_with_an_unwritable_cache(&dir, &cache);
}

/// The README shows this fixture's output; keep the two in step.
#[test]
fn the_readme_example_shows_every_copy() {
    let dir = scratch("readme");
    let source = std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/example.rs"),
    )
    .expect("fixture");
    let binary = build(&dir, "example", &source);
    let (ok, stdout, stderr) = tool(&[
        "track",
        &binary.display().to_string(),
        "--name",
        "example",
        "--triple",
        "t",
        "--rustc",
        "r",
        "--build-conditions",
        "",
        "--commit",
        "h",
        "--cache-dir",
        &dir.join("cache").display().to_string(),
        "--no-record",
        "--own-crates",
        "app",
    ]);
    assert!(ok, "{stderr}");
    let row = |name: &str| {
        stdout
            .lines()
            .find(|line| line.ends_with(&format!("  {name}")))
            .map(|line| line.split_whitespace().nth(1).unwrap_or("").to_owned())
    };
    assert_eq!(row("app::describe").as_deref(), Some("5"), "{stdout}");
    assert!(stdout.contains("  note: "), "{stdout}");
}

/// A Windows PDB names a generic function's copies only in the debug
/// information of the object that holds them: with line tables the tool
/// counts both copies, without debug information it stops with the reason
/// instead of a report that misses them.
#[cfg(windows)]
#[test]
fn a_windows_build_needs_line_tables_and_says_so_without_them() {
    let dir = scratch("windows-debuginfo");
    for (level, expected) in [("line-tables-only", true), ("0", false)] {
        let name = format!("app{}", level.replace('-', "_"));
        let binary = build_with(&dir, &name, PROGRAM, &["-C", &format!("debuginfo={level}")]);
        let (ok, stdout, stderr) = tool(&track_args(
            &binary,
            &dir.join("cache"),
            "h",
            "",
            &["--no-record"],
        ));
        assert_eq!(ok, expected, "{level}: {stderr}");
        if expected {
            assert!(stdout.contains("app::widen"), "{stdout}");
        } else {
            assert!(stdout.is_empty());
            assert_eq!(stderr.lines().count(), 1, "{stderr}");
            assert!(
                stderr.starts_with(
                    "mono-watch: app: no procedure records for the executable's own code"
                ),
                "{stderr}"
            );
        }
    }
}

/// `show` needs nothing but the executable.
#[test]
fn show_needs_only_the_executable() {
    let dir = scratch("show");
    let binary = build(&dir, "app", PROGRAM);
    let (ok, stdout, stderr) = tool(&["show", &binary.display().to_string(), "-n", "0"]);
    assert!(ok, "{stderr}");
    assert!(stdout.starts_with("mono-watch: app"), "{stdout}");
    assert!(stdout.contains("  base: none\n"), "{stdout}");
    assert!(
        stdout
            .lines()
            .any(|l| l.ends_with("app::widen") && l.contains("  2  ")),
        "{stdout}"
    );
    // Nothing is written beside the executable.
    let entries = std::fs::read_dir(&dir).expect("dir").count();
    let (ok, _, _) = tool(&["show", &binary.display().to_string()]);
    assert!(ok);
    assert_eq!(std::fs::read_dir(&dir).expect("dir").count(), entries);
}

/// `diff` takes two executables, two records, or one of each, and gives the
/// same changes for all.
#[test]
fn diff_compares_executables_and_records_alike() {
    let dir = scratch("diff");
    let old = build(&dir, "old", PROGRAM);
    let new = build(
        &dir,
        "new",
        &PROGRAM.replace("+ widen(2u32)", "+ widen(2u32) + widen(3u16)"),
    );
    let record = |binary: &Path, commit: &str| {
        let out = dir.join(format!("{commit}.json"));
        let (ok, _, stderr) = tool(&track_args(
            binary,
            &dir.join("cache"),
            commit,
            "",
            &["--no-record", "--record-out", &out.display().to_string()],
        ));
        assert!(ok, "{stderr}");
        out
    };
    let old_record = record(&old, "aaaaaaaaaaaa");
    let new_record = record(&new, "bbbbbbbbbbbb");
    let changes = |stdout: &str| {
        stdout
            .lines()
            .skip_while(|l| !l.contains("increases"))
            .take_while(|l| !l.contains("duplicated"))
            .map(str::to_owned)
            .collect::<Vec<_>>()
    };
    let mut seen = Vec::new();
    for (a, b) in [
        (&old, &new),
        (&old_record, &new_record),
        (&old_record, &new),
    ] {
        let (ok, stdout, stderr) =
            tool(&["diff", &a.display().to_string(), &b.display().to_string()]);
        assert!(ok, "{stderr}");
        assert!(stdout.contains("app::widen  copies 2→3"), "{stdout}");
        seen.push(changes(&stdout));
    }
    assert_eq!(seen[0], seen[1]);
    assert_eq!(seen[1], seen[2]);
    let (ok, stdout, _) = tool(&[
        "diff",
        &old_record.display().to_string(),
        &new_record.display().to_string(),
    ]);
    assert!(ok);
    assert!(stdout.contains("  base aaaaaaaaa\n"), "{stdout}");
}

/// `--format json` gives one JSON document on stdout for every command.
#[test]
fn every_command_writes_json() {
    let dir = scratch("json");
    let binary = build(&dir, "app", PROGRAM);
    let binary = binary.display().to_string();
    let cache = dir.join("cache").display().to_string();
    let track = [
        "track",
        &binary,
        "--name",
        "app",
        "--triple",
        "t",
        "--rustc",
        "r",
        "--build-conditions",
        "",
        "--commit",
        "aaaaaaaaaaaa",
        "--cache-dir",
        &cache,
        "--format",
        "json",
    ];
    for args in [
        &["show", &binary, "--format", "json"][..],
        &["diff", &binary, &binary, "--format=json"],
        &track,
        &[&track[..], &["--base", "aaaaaaaaaaaa"]].concat(),
    ] {
        let (ok, stdout, stderr) = tool(args);
        assert!(ok, "{args:?}: {stderr}");
        let value: serde_json::Value = serde_json::from_str(&stdout).expect("one JSON document");
        assert_eq!(value["format"], "mono-watch-report");
        let widen = value["groups"]
            .as_array()
            .unwrap()
            .iter()
            .find(|g| g["key"].as_str().is_some_and(|k| k.ends_with("::widen")))
            .expect("widen");
        assert_eq!(widen["copies"], 2, "{args:?}");
    }
    let (_, stdout, _) = tool(&[&track[..], &["--base", "aaaaaaaaaaaa"]].concat());
    let value: serde_json::Value = serde_json::from_str(&stdout).unwrap();
    assert_eq!(value["base"]["status"], "found");
    assert_eq!(value["changes"], serde_json::json!([]));
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
#[test]
fn compiler_observation_is_separate_from_build_conditions_and_records() {
    let dir = scratch("compiler-metadata");
    let extra: &[&str] = if cfg!(target_os = "macos") {
        &["-C", "debuginfo=2", "-C", "split-debuginfo=packed"]
    } else {
        &["-C", "debuginfo=2"]
    };
    let binary = build_with(&dir, "app", PROGRAM, extra);
    #[cfg(target_os = "macos")]
    let debug_file = |name: &str| {
        dir.join(format!("{name}.dSYM/Contents/Resources/DWARF"))
            .join(name)
    };
    #[cfg(target_os = "macos")]
    std::fs::OpenOptions::new()
        .write(true)
        .open(debug_file("app"))
        .unwrap()
        .set_len(128 * 1024 * 1024)
        .unwrap();
    let binary = binary.to_str().unwrap();
    let version = Command::new(std::env::var_os("RUSTC").unwrap_or_else(|| "rustc".into()))
        .arg("--version")
        .output()
        .expect("rustc --version");
    assert!(version.status.success());
    let version = std::str::from_utf8(&version.stdout)
        .unwrap()
        .split_whitespace()
        .nth(1)
        .unwrap();
    let source = if cfg!(target_os = "macos") {
        "dsym"
    } else {
        "dwarf"
    };
    let observation = serde_json::json!({"version": version, "source": source});
    for args in [
        &["show", binary, "--format", "json"][..],
        &["diff", binary, binary, "--format", "json"],
    ] {
        let (ok, stdout, stderr) = tool(args);
        assert!(ok, "{stderr}");
        let report: serde_json::Value = serde_json::from_str(&stdout).unwrap();
        assert_eq!(report["target"]["detected_rustc"], observation);
        assert!(report["target"]["rustc"].is_null());
        assert!(report["target"]["build_key"].is_null());
    }

    let cache = dir.join("cache");
    let record = dir.join("record.json");
    let (ok, stdout, stderr) = tool(&[
        "track",
        binary,
        "--name",
        "app",
        "--triple",
        "explicit-target",
        "--rustc",
        "explicit-rustc",
        "--build-conditions",
        "",
        "--commit",
        "abc",
        "--cache-dir",
        cache.to_str().unwrap(),
        "--record-out",
        record.to_str().unwrap(),
        "--no-record",
        "--format",
        "json",
    ]);
    assert!(ok, "{stderr}");
    let report: serde_json::Value = serde_json::from_str(&stdout).unwrap();
    assert_eq!(report["target"]["detected_rustc"], observation);
    assert_eq!(report["target"]["rustc"], "explicit-rustc");
    assert!(
        !std::fs::read_to_string(record)
            .unwrap()
            .contains("detected_rustc")
    );

    #[cfg(target_os = "macos")]
    {
        build_with(&dir, "other", r#"fn main() { println!("other"); }"#, extra);
        std::fs::copy(debug_file("other"), debug_file("app")).unwrap();
        std::fs::OpenOptions::new()
            .write(true)
            .open(debug_file("app"))
            .unwrap()
            .set_len(128 * 1024 * 1024)
            .unwrap();
        let (ok, stdout, stderr) = tool(&["show", binary, "--format", "json"]);
        assert!(ok, "{stderr}");
        let report: serde_json::Value = serde_json::from_str(&stdout).unwrap();
        assert!(report["target"].get("detected_rustc").is_none());
    }
}

/// `diff` compares records built under other conditions (a toolchain update,
/// another profile) instead of refusing, and names what differs.
#[test]
fn diff_names_the_conditions_that_differ() {
    let dir = scratch("diff-conditions");
    let binary = build(&dir, "app", PROGRAM).display().to_string();
    let record = |rustc: &str, file: &str| {
        let out = dir.join(file).display().to_string();
        let (ok, _, stderr) = tool(&[
            "track",
            &binary,
            "--name",
            "app",
            "--triple",
            "t",
            "--rustc",
            rustc,
            "--build-conditions",
            "",
            "--commit",
            "aaaaaaaaaaaa",
            "--cache-dir",
            &dir.join("cache").display().to_string(),
            "--no-record",
            "--record-out",
            &out,
        ]);
        assert!(ok, "{stderr}");
        out
    };
    let old = record("rustc 1.99.0", "old.json");
    let new = record("rustc 1.100.1", "new.json");
    let (ok, stdout, stderr) = tool(&["diff", &old, &new]);
    assert!(ok, "{stderr}");
    assert!(
        stdout.contains("  conditions differ: rustc 1.99.0 -> rustc 1.100.1\n"),
        "{stdout}"
    );
    let (ok, stdout, _) = tool(&["diff", &old, &new, "--format", "json"]);
    assert!(ok);
    let value: serde_json::Value = serde_json::from_str(&stdout).unwrap();
    assert_eq!(value["base"]["conditions"], "differ");
    assert_eq!(
        value["base"]["conditions_differ"],
        serde_json::json!(["rustc"])
    );
    let (ok, stdout, _) = tool(&["diff", &old, &binary, "--format", "json"]);
    assert!(ok);
    let value: serde_json::Value = serde_json::from_str(&stdout).unwrap();
    assert_eq!(value["base"]["conditions"], "unknown");
}

#[test]
fn distinct_v0_closure_sites_keep_their_ordinal_across_instantiations() {
    let program = r#"
use std::hint::black_box;

#[inline(never)]
fn call(function: &dyn Fn(u64) -> u64, value: u64) -> u64 {
    black_box(function)(value)
}

#[inline(never)]
fn demo(input: u64) -> u64 {
    let first = |value: u64| black_box(value).wrapping_add(17);
    let second = |value: u64| black_box(value).wrapping_mul(19);
    call(&first, input) ^ call(&second, input)
}

#[inline(never)]
fn generic<T>(input: u64) -> u64 {
    let add_size = |value: u64| black_box(value).wrapping_add(size_of::<T>() as u64);
    call(&add_size, input)
}

fn main() {
    let value = black_box(3);
    println!("{}", demo(value) ^ generic::<u8>(value) ^ generic::<u32>(value));
}
"#;
    let dir = scratch("closure-sites");
    let mut flags = vec!["-C", "symbol-mangling-version=v0"];
    if cfg!(windows) {
        flags.extend(["-C", "debuginfo=line-tables-only"]);
    }
    let binary = build_with(&dir, "app", program, &flags);
    let analysis =
        mono_watch::analyze_file(&binary, &mono_watch::ReadOptions::default()).expect("analyze");
    let groups = |function: &str| {
        analysis
            .groups
            .iter()
            .filter_map(|group| {
                let suffix = group.key.strip_prefix(function)?;
                ((suffix.starts_with('{') || suffix.starts_with("closure$"))
                    && !suffix.contains("::"))
                .then_some((suffix, group.copies))
            })
            .collect::<std::collections::BTreeMap<_, _>>()
    };
    let (first, second) = if cfg!(windows) {
        ("closure$0", "closure$1")
    } else {
        ("{closure#0}", "{closure#1}")
    };
    assert_eq!(
        groups("app::demo::"),
        std::collections::BTreeMap::from([(first, 1), (second, 1)])
    );
    assert_eq!(
        groups("app::generic::"),
        std::collections::BTreeMap::from([(first, 2)])
    );
    if cfg!(windows) {
        // CodeView has its own naming convention; the v0 migration below
        // applies to records from formats that carry v0 symbol names.
        return;
    }

    let mut old: serde_json::Value = serde_json::from_str(
        &mono_watch::Record::new(
            mono_watch::Conditions::new("app", "", "", ""),
            "old",
            analysis,
        )
        .to_json_string(),
    )
    .unwrap();
    old["schema"] = 1.into();
    old.as_object_mut().unwrap().remove("grouping_rules");
    // A pre-0.2.1 record used an unnumbered key for this generic closure.
    let old_groups = old["groups"].as_array_mut().expect("record groups");
    let closure = old_groups
        .iter_mut()
        .find(|group| group["key"] == "app::generic::{closure#0}")
        .expect("generic closure");
    closure["key"] = serde_json::json!("app::generic::{closure}");
    let old_path = dir.join("old.json");
    std::fs::write(&old_path, old.to_string()).unwrap();
    let (ok, stdout, stderr) = tool(&[
        "diff",
        old_path.to_str().unwrap(),
        binary.to_str().unwrap(),
        "--format",
        "json",
    ]);
    assert!(ok, "{stderr}");
    assert!(stderr.is_empty(), "{stderr}");
    let report: serde_json::Value = serde_json::from_str(&stdout).unwrap();
    assert_eq!(report["base"]["grouping"], "unknown");
    assert_eq!(report["base"]["text_delta"], 0);
    assert!(report["changes"].is_null());
}

#[test]
fn track_compares_the_previous_record_before_replacing_the_same_commit() {
    let dir = scratch("same-commit-base");
    let cache = dir.join("cache");
    let base = build(&dir, "base", PROGRAM);
    let head = build(
        &dir,
        "head",
        &PROGRAM.replace("+ widen(2u32)", "+ widen(2u32) + widen(3u16)"),
    );
    let common = [
        "--name",
        "app",
        "--triple",
        "target",
        "--rustc",
        "rustc",
        "--build-conditions",
        "release",
        "--commit",
        "same",
        "--cache-dir",
        cache.to_str().unwrap(),
    ];
    let (ok, stdout, stderr) = tool(&[&["track", base.to_str().unwrap()][..], &common].concat());
    assert!(ok, "{stdout}{stderr}");
    let (ok, stdout, stderr) = tool(
        &[
            &["track", head.to_str().unwrap()][..],
            &common,
            &["--base", "same"],
        ]
        .concat(),
    );
    assert!(ok, "{stderr}");
    assert!(stdout.contains("app::widen  copies 2→3"), "{stdout}");
    let (ok, stdout, stderr) = tool(
        &[
            &["track", head.to_str().unwrap()][..],
            &common,
            &["--base", "same", "--no-record"],
        ]
        .concat(),
    );
    assert!(ok, "{stderr}");
    assert!(!stdout.contains("app::widen  copies 2→3"), "{stdout}");
}

#[cfg(windows)]
#[test]
fn a_local_adjacent_pdb_is_used_when_the_linked_path_cannot_be_read() {
    let dir = scratch("pdb-fallback");
    let original = build(&dir, "app", PROGRAM);
    let moved = dir.join("moved");
    std::fs::create_dir(&moved).unwrap();
    let executable = moved.join("app");
    std::fs::copy(&original, &executable).unwrap();
    std::fs::copy(
        original.with_extension("pdb"),
        executable.with_extension("pdb"),
    )
    .unwrap();
    std::fs::write(original.with_extension("pdb"), b"unreadable PDB contents").unwrap();
    let analysis = mono_watch::analyze_file(&executable, &mono_watch::ReadOptions::default())
        .expect("the adjacent PDB should be tried");
    assert!(
        analysis
            .groups
            .iter()
            .any(|group| group.key == "app::widen" && group.copies == 2)
    );
}

#[cfg(windows)]
#[test]
fn pe_requires_the_age_of_the_original_link_in_addition_to_its_guid() {
    use object::Object as _;
    let dir = scratch("pdb-age");
    let binary = build(&dir, "app", PROGRAM);
    let mut image = std::fs::read(&binary).unwrap();
    let pdb_bytes = std::fs::read(binary.with_extension("pdb")).unwrap();
    let file = object::File::parse(image.as_slice()).unwrap();
    let cv = file.pdb_info().unwrap().unwrap();
    let age = cv.age();
    let guid = cv.guid();
    let mut pdb = pdb2::PDB::open(std::io::Cursor::new(&pdb_bytes)).unwrap();
    assert_eq!(pdb.debug_information().unwrap().age(), Some(age));
    mono_watch::analyze_pe(&image, &pdb_bytes).expect("unmodified linked pair");
    let header = image
        .windows(24)
        .position(|bytes| {
            bytes[..4] == *b"RSDS" && bytes[4..20] == guid && bytes[20..24] == age.to_le_bytes()
        })
        .expect("CodeView record");
    image[header + 20..header + 24].copy_from_slice(&age.checked_add(1).unwrap().to_le_bytes());
    let error = mono_watch::analyze_pe(&image, &pdb_bytes).expect_err("different link age");
    assert_eq!(error.kind(), mono_watch::ErrorKind::Pdb);
}

#[test]
fn diff_reads_a_record_from_stdin() {
    use std::io::Write as _;
    use std::process::Stdio;
    let dir = scratch("diff-stdin");
    let binary = build(&dir, "app", PROGRAM);
    let analysis = mono_watch::analyze_file(&binary, &mono_watch::ReadOptions::default()).unwrap();
    let record = mono_watch::Record::new(
        mono_watch::Conditions::new("app", "", "", ""),
        "base",
        analysis,
    );
    let mut child = Command::new(env!("CARGO_BIN_EXE_mono-watch"))
        .args(["diff", "-", binary.to_str().unwrap(), "--format", "json"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    // More than one read buffer of leading whitespace is valid JSON.
    let mut stdin = child.stdin.take().unwrap();
    let sent =
        stdin.write_all(format!("{}{}", " ".repeat(10_000), record.to_json_string()).as_bytes());
    drop(stdin);
    let output = child.wait_with_output().unwrap();
    assert!(output.status.success(), "{output:?}");
    sent.unwrap();
    let report: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(report["changes"], serde_json::json!([]));
}
