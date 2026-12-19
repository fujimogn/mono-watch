//! Broken input must give a reason or a consistent analysis, never a panic.
//! The inputs come from a fixed pseudo-random sequence, so a failure always
//! reproduces.

use std::path::Path;
use std::process::Command;

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        // xorshift64*
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_f491_4f6c_dd1d)
    }

    fn below(&mut self, bound: usize) -> usize {
        usize::try_from(self.next() % u64::try_from(bound).expect("bound")).expect("index")
    }
}

fn real_executable() -> Vec<u8> {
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
    let status = Command::new(rustc)
        .args(["-O", "--edition", "2024", "-o"])
        .arg(&output)
        .arg(&source)
        .status()
        .expect("rustc");
    assert!(status.success());
    std::fs::read(output).expect("read")
}

fn check(data: &[u8]) {
    if let Ok(analysis) = mono_watch::analyze(data) {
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
    let original = real_executable();
    check(&original);
    let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
    for _ in 0..300 {
        let cut = rng.below(original.len());
        check(&original[..cut]);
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
        check(&data);
    }
}

#[test]
fn arbitrary_symbol_names_never_panic() {
    const PIECES: &[&str] = &[
        "<",
        ">",
        "::",
        " as ",
        "&",
        "mut ",
        "dyn ",
        "[",
        "]",
        ";",
        "(",
        ")",
        "->",
        "{",
        "}",
        "#1",
        "closure",
        "a",
        "b::c",
        "u8",
        "$LT$",
        "$GT$",
        "_ZN",
        "_R",
        "E",
        "17h0123456789abcdef",
        "\u{fffd}",
        " ",
    ];
    let mut rng = Rng(42);
    for _ in 0..20_000 {
        let mut name = String::new();
        for _ in 0..rng.below(24) {
            name.push_str(PIECES[rng.below(PIECES.len())]);
        }
        let key = mono_watch::group_key(&name);
        let _ = mono_watch::crate_of(&key);
        let _ = mono_watch::crate_of(&name);
    }
}
