//! Builds a tiny program with the real rustc and checks that the tool sees
//! the two copies of a generic function, then records and compares it.

use std::path::Path;
use std::process::Command;

const PROGRAM: &str = r#"
#[inline(never)]
fn widen<T: Copy + Into<u64>>(x: T) -> u64 { std::hint::black_box(x).into() * 3 }
fn main() { println!("{}", widen(1u8) + widen(2u32)); }
"#;

fn build(dir: &Path, name: &str, program: &str) -> std::path::PathBuf {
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
        .env_remove("RUSTFLAGS")
        .status()
        .expect("run rustc");
    assert!(status.success(), "rustc failed");
    output
}

fn tool(args: &[&str]) -> (bool, String, String) {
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
    let analysis = mono_watch::analyze(&std::fs::read(&binary).expect("read")).expect("analyze");
    let widen = analysis
        .groups
        .iter()
        .find(|g| g.key.ends_with("::widen"))
        .expect("widen group");
    assert_eq!(widen.copies, 2);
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
            "--binary".to_owned(),
            binary.display().to_string(),
            "--name".to_owned(),
            "app".to_owned(),
            "--triple".to_owned(),
            "t".to_owned(),
            "--rustc".to_owned(),
            "r".to_owned(),
            "--build-conditions".to_owned(),
            conditions.to_owned(),
            "--head".to_owned(),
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
    assert!(stdout.contains("base aaaaaaaaa (merge-base)"), "{stdout}");
    assert!(stdout.contains("app::widen  copies 2→3"), "{stdout}");
    let (ok, stdout, _) = common(
        &head,
        "cccccccccccc",
        "rustflags=-Ctarget-cpu=native",
        Some("aaaaaaaaaaaa"),
    );
    assert!(ok);
    assert!(
        stdout.contains("no base (no record for merge-base aaaaaaaaa)"),
        "{stdout}"
    );
    let base_record = mono_watch::cache_path(&cache, "app", "t", "r", "rustflags=", "aaaaaaaaaaaa");
    std::fs::write(&base_record, "{").expect("break the base record");
    let (ok, stdout, _) = common(&head, "dddddddddddd", "rustflags=", Some("aaaaaaaaaaaa"));
    assert!(ok);
    assert!(
        stdout.contains("no base (record for merge-base aaaaaaaaa is unreadable: "),
        "{stdout}"
    );
}

#[test]
fn a_stripped_executable_exits_2_with_one_line() {
    let dir = scratch("stripped");
    let binary = build(&dir, "app", PROGRAM);
    let status = Command::new("strip")
        .arg(&binary)
        .status()
        .expect("run strip");
    assert!(status.success());
    let (ok, stdout, stderr) = tool(&[
        "--binary",
        &binary.display().to_string(),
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
        &dir.join("cache").display().to_string(),
    ]);
    assert!(!ok);
    assert!(stdout.is_empty());
    assert_eq!(stderr.lines().count(), 1, "{stderr}");
    assert!(
        stderr.starts_with("mono-watch: app: no function symbols"),
        "{stderr}"
    );
}

#[test]
fn an_unwritable_cache_still_gives_the_report_with_a_note() {
    use std::os::unix::fs::PermissionsExt;
    let dir = scratch("unwritable");
    let binary = build(&dir, "app", PROGRAM);
    let cache = dir.join("cache");
    std::fs::create_dir_all(&cache).expect("cache");
    std::fs::set_permissions(&cache, std::fs::Permissions::from_mode(0o555)).expect("chmod");
    let (ok, stdout, stderr) = tool(&[
        "--binary",
        &binary.display().to_string(),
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
        &cache.display().to_string(),
    ]);
    std::fs::set_permissions(&cache, std::fs::Permissions::from_mode(0o755)).expect("chmod back");
    assert!(ok, "{stderr}");
    assert!(stdout.contains("duplicated (2+ copies"), "{stdout}");
    assert!(
        stdout.contains("record not saved: cannot create"),
        "{stdout}"
    );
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
        "--binary",
        &binary.display().to_string(),
        "--name",
        "example",
        "--triple",
        "t",
        "--rustc",
        "r",
        "--build-conditions",
        "",
        "--head",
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
