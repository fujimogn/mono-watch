//! Broken input must give a reason or a consistent analysis, never a panic.
//! The inputs come from a fixed pseudo-random sequence, so a failure always
//! reproduces.

use std::path::{Path, PathBuf};
use std::process::Command;

#[path = "../src/test_support/rng.rs"]
mod rng;
use rng::Rng;

fn real_executable() -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("robustness");
    std::fs::create_dir_all(&dir).expect("dir");
    let source = dir.join("app.rs");
    std::fs::write(
        &source,
        "#[inline(never)] fn w<T: Into<u64>>(x: T) -> u64 { x.into() }\nfn main() { println!(\"{}\", w(1u8) + w(2u32)); }\n",
    )
    .expect("source");
    let output = dir.join("app");
    let rustc = std::env::var("RUSTC").unwrap_or_else(|_| "rustc".to_owned());
    let mut command = Command::new(rustc);
    if cfg!(windows) {
        command.args(["-C", "debuginfo=line-tables-only"]);
    }
    let status = command
        .args(["-O", "--edition", "2024", "-o"])
        .arg(&output)
        .arg(&source)
        .status()
        .expect("rustc");
    assert!(status.success());
    output
}

fn check(data: &[u8], pdb: Option<&[u8]>) {
    let outcome = match pdb {
        Some(pdb) => mono_watch::analyze_pe(data, pdb),
        None => mono_watch::analyze(data),
    };
    if let Ok(analysis) = outcome {
        assert!(analysis.counted_bytes <= analysis.text_bytes);
        let grouped = analysis
            .groups
            .iter()
            .try_fold(0u64, |sum, g| sum.checked_add(g.bytes))
            .expect("group sizes fit");
        assert_eq!(grouped, analysis.counted_bytes);
        assert!(analysis.groups.iter().all(|g| g.copies > 0 && g.bytes > 0));
    }
}

#[test]
fn truncated_and_corrupted_executables_never_panic() {
    let executable = real_executable();
    let original = std::fs::read(&executable).expect("read executable");
    let pdb = cfg!(windows).then(|| std::fs::read(executable.with_extension("pdb")).expect("PDB"));
    let pdb = pdb.as_deref();
    if let Some(pdb) = pdb {
        mono_watch::analyze_pe(&original, pdb).expect("valid fixture pair");
        let truncated = &pdb[..8];
        let path = executable.with_extension("truncated.pdb");
        std::fs::write(&path, truncated).expect("write truncated PDB");
        let mut options = mono_watch::ReadOptions::default();
        options.pdb = Some(path.clone());
        let from_file =
            mono_watch::analyze_file(&executable, &options).expect_err("truncated PDB file");
        let from_bytes =
            mono_watch::analyze_pe(&original, truncated).expect_err("truncated PDB bytes");
        assert_eq!(from_file.kind(), mono_watch::ErrorKind::Pdb);
        assert_eq!(from_file.path(), Some(path.as_path()));
        assert_eq!(from_file.report(), from_bytes.report());
    }
    check(&original, pdb);
    let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
    for _ in 0..300 {
        let cut = rng.below(original.len());
        check(&original[..cut], pdb);
    }
    for _ in 0..400 {
        let mut data = original.clone();
        for _ in 0..=rng.below(16) {
            let at = rng.below(data.len());
            // Bias towards the headers and tables at the start of the file.
            let at = if rng.below(2) == 0 {
                at % 4096.min(data.len())
            } else {
                at
            };
            data[at] = u8::try_from(rng.next() & 0xff).expect("byte");
        }
        check(&data, pdb);
    }
    if let Some(pdb) = pdb {
        for _ in 0..60 {
            let cut = rng.below(pdb.len());
            check(&original, Some(&pdb[..cut]));
        }
        for _ in 0..60 {
            let mut corrupt = pdb.to_vec();
            let at = rng.below(corrupt.len());
            corrupt[at] ^= 0xff;
            check(&original, Some(&corrupt));
        }
    }
}
