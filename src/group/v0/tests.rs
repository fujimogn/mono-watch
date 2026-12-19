//! The v0 printer against the reference (`rustc-demangle`, then the
//! normalizer of 0.1.0): hand-written symbols, generated ones, broken ones,
//! symbol lists from real executables kept in the repository, and every
//! symbol of a program that rustc builds here in both manglings.

use std::path::Path;
use std::process::Command;

use object::{Object, ObjectSymbol};

use super::demangle;
use crate::reference::group_key as reference_key;

/// Whether the printer handled `raw` itself, without falling back.
fn handled(raw: &str) -> bool {
    demangle(raw, &mut String::new(), &mut Vec::new())
}

fn assert_same_key(raw: &str) {
    assert_eq!(crate::group::group_key(raw), reference_key(raw), "{raw:?}");
}

#[test]
fn hand_written_symbols_take_the_fast_path_and_match() {
    for raw in [
        // From rustc 1.100.1: a generic function, an inherent and a trait
        // method of a generic type, closures.
        "_RINvCsVq7X8N0gnP_1m3gfnhEB2_",
        "_RNvMCsVq7X8N0gnP_1mINtB2_3BarhE3getB2_",
        "_RNvXs_CsVq7X8N0gnP_1mINtB4_3BarhENtB4_2Tr3runB4_",
        "_RNCINvCsVq7X8N0gnP_1m3gfnhE0B4_",
        "_RNCINvCsVq7X8N0gnP_1m2afhE0B4_",
        // The ending LLVM and the linker add.
        "_RINvCsVq7X8N0gnP_1m3gfnhEB2_.llvm.1234ABCD",
        "_RINvCsVq7X8N0gnP_1m3gfnhEB2_.cold",
        "_RINvCsVq7X8N0gnP_1m3gfnhEB2_.cold.1",
        // `<[u8; 4] as m::Tr>::go`, `<&str as m::Tr>::go`, a raw pointer.
        "_RNvXCs1_1mAhj4_NtB2_2Tr2go",
        "_RNvXCs1_1mRL_eNtB2_2Tr2go",
        "_RNvXCs1_1mPhNtB2_2Tr2go",
        // `<fn(u8) -> u16 as m::Tr>::go` and `<for<'a> fn(&'a u8) as m::Tr>::go`.
        "_RNvXCs1_1mFhEtNtB2_2Tr2go",
        "_RNvXCs1_1mFG_RL0_hEuNtB2_2Tr2go",
        // `<dyn m::Tr<u8, Out = u16> + 'static as m::Tr>::go`: the bindings
        // go with the arguments; the stripper also removes `<'a>` after `for`.
        "_RNvXCs1_1mDINtB2_2TrhEp3OuttEL_NtB2_2Tr2go",
        "_RNvXCs1_1mDG_NtB2_2Trp3OutRL0_hEL_NtB2_2Tr2go",
        // A tuple, `unsafe extern "C"`, a shim, a namespaced name.
        "_RNvXCs1_1mThtENtB2_2Tr2go",
        "_RNvXCs1_1mFUKCEuNtB2_2Tr2go",
        "_RNSNvCs1_1m1f6vtable",
        "_RNvNtCs1_1m1a1f",
        // Constants inside the arguments, which are not written.
        "_RINvCs1_1m1fKj4_Kan5_Kb1_Kc61_KpEB2_",
        // The instantiating crate is checked, not printed.
        "_RINvCs1_1m1fhECs2_3std",
    ] {
        assert!(handled(raw), "falls back: {raw}");
        assert_same_key(raw);
    }
}

#[test]
fn symbols_the_reference_rejects_or_marks_fall_back() {
    for raw in [
        "",
        "_R",
        "_Rx",
        "_RC",
        "_RNvC1_1m",
        "_RINvCs1_1m1fhEB",
        // A lifetime outside any binder prints `{invalid syntax}`.
        "_RINvCs1_1m1fL0_EB2_",
        // A `<` in a char constant would unbalance the stripped list.
        "_RINvCs1_1m1fKc3c_EB2_",
        // Punycode and identifiers that are not ASCII words.
        "_RNvCs1_1mu7gdh_5qa",
        "_RNvCs1_1m3a$b",
        "_RINvCs1_1m1fhEB2_x",
        "_ZN1m3gfn17h0bdf433eb6464b2cE",
        "memcpy",
    ] {
        assert!(!handled(raw), "handled: {raw}");
        assert_same_key(raw);
    }
}

/// xorshift64*: a fixed seed makes every failure reproducible.
struct Random(u64);

impl Random {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_f491_4f6c_dd1d)
    }

    fn below(&mut self, n: usize) -> usize {
        usize::try_from(self.next() % n as u64).expect("fits")
    }

    fn one_in(&mut self, n: usize) -> bool {
        self.below(n) == 0
    }
}

fn base62(value: u64) -> String {
    if value == 0 {
        return "_".to_owned();
    }
    const DIGITS: &[u8] = b"0123456789abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ";
    let mut rest = value - 1;
    let mut digits = Vec::new();
    loop {
        digits.push(DIGITS[usize::try_from(rest % 62).expect("fits")]);
        rest /= 62;
        if rest == 0 {
            break;
        }
    }
    digits.reverse();
    digits.push(b'_');
    String::from_utf8(digits).expect("ASCII")
}

/// Writes symbols in the v0 grammar: mostly what rustc writes, sometimes
/// what only the grammar allows (odd identifiers, lifetimes out of range,
/// characters the stripper counts).
struct Generator {
    random: Random,
    sym: String,
    paths: Vec<usize>,
    types: Vec<usize>,
    consts: Vec<usize>,
    binders: u64,
    budget: usize,
}

impl Generator {
    fn symbol(&mut self) -> String {
        self.sym.clear();
        self.paths.clear();
        self.types.clear();
        self.consts.clear();
        self.binders = 0;
        self.budget = 4 + self.random.below(40);
        self.path();
        if self.random.one_in(3) {
            self.sym.push('C');
            self.disambiguator();
            self.ident();
        }
        let ending = match self.random.below(12) {
            0 => ".llvm.1F2E3D",
            1 => ".cold",
            2 => ".llvm.xyz",
            3 => "?",
            _ => "",
        };
        format!("_R{}{ending}", self.sym)
    }

    fn spend(&mut self) -> bool {
        if self.budget == 0 {
            return false;
        }
        self.budget -= 1;
        true
    }

    fn disambiguator(&mut self) {
        if self.random.one_in(2) {
            self.sym.push('s');
            let value = self.random.next() % 5000;
            self.sym.push_str(&base62(value));
        }
    }

    fn ident(&mut self) {
        const WORD: &[u8] = b"abcxyzABZ019_";
        let length = if self.random.one_in(8) {
            0
        } else {
            1 + self.random.below(8)
        };
        let mut word: String = (0..length)
            .map(|_| char::from(WORD[self.random.below(WORD.len())]))
            .collect();
        let punycode = self.random.one_in(60);
        if self.random.one_in(80) {
            word.push(['<', '>', '$', '{', '#', ' '][self.random.below(6)]);
        }
        if punycode {
            word = "gdh_5qa".to_owned();
            self.sym.push('u');
        }
        self.sym.push_str(&word.len().to_string());
        if word.starts_with(|c: char| c.is_ascii_digit() || c == '_') {
            self.sym.push('_');
        }
        self.sym.push_str(&word);
    }

    fn backref(&mut self, targets: fn(&Self) -> &Vec<usize>) -> bool {
        let count = targets(self).len();
        if count == 0 || !self.random.one_in(3) {
            return false;
        }
        let pick = self.random.below(count);
        let target = targets(self)[pick];
        self.sym.push('B');
        self.sym.push_str(&base62(target as u64));
        true
    }

    fn path(&mut self) {
        let start = self.sym.len();
        if !self.spend() || self.random.one_in(4) {
            self.sym.push('C');
            self.disambiguator();
            self.ident();
            self.paths.push(start);
            return;
        }
        if self.backref(|g| &g.paths) {
            self.paths.push(start);
            return;
        }
        match self.random.below(10) {
            0..=3 => {
                self.sym.push('N');
                let ns = ['v', 't', 'C', 'S', 'C', 'v', 'A', 'z'][self.random.below(8)];
                self.sym.push(ns);
                self.path();
                self.disambiguator();
                self.ident();
            }
            4..=6 => {
                self.sym.push('I');
                self.path();
                self.arguments();
            }
            7 => {
                self.sym.push('M');
                self.disambiguator();
                self.path();
                self.ty();
            }
            8 => {
                self.sym.push('X');
                self.disambiguator();
                self.path();
                self.ty();
                self.path();
            }
            _ => {
                self.sym.push('Y');
                self.ty();
                self.path();
            }
        }
        self.paths.push(start);
    }

    fn arguments(&mut self) {
        for _ in 0..1 + self.random.below(3) {
            match self.random.below(8) {
                0 => self.lifetime(),
                1 => {
                    self.sym.push('K');
                    self.constant();
                }
                _ => self.ty(),
            }
        }
        self.sym.push('E');
    }

    fn lifetime(&mut self) {
        self.sym.push('L');
        let index = if self.random.one_in(30) {
            self.binders + 1
        } else {
            self.random.next() % (self.binders + 1)
        };
        self.sym.push_str(&base62(index));
    }

    fn binder(&mut self) -> u64 {
        if self.random.one_in(2) {
            return 0;
        }
        let bound = 1 + self.random.next() % 3;
        self.sym.push('G');
        self.sym.push_str(&base62(bound - 1));
        bound
    }

    fn ty(&mut self) {
        let start = self.sym.len();
        if !self.spend() || self.random.one_in(3) {
            self.sym
                .push(char::from(b"bceuaslxnihtmyojfdzp"[self.random.below(20)]));
            return;
        }
        if self.backref(|g| &g.types) {
            self.types.push(start);
            return;
        }
        match self.random.below(13) {
            0 => {
                self.sym.push(['R', 'Q'][self.random.below(2)]);
                if self.random.one_in(2) {
                    self.lifetime();
                }
                self.ty();
            }
            1 => {
                self.sym.push(['P', 'O'][self.random.below(2)]);
                self.ty();
            }
            2 => {
                self.sym.push('A');
                self.ty();
                self.constant();
            }
            3 => {
                self.sym.push('S');
                self.ty();
            }
            4 => {
                self.sym.push('T');
                for _ in 0..self.random.below(3) {
                    self.ty();
                }
                self.sym.push('E');
            }
            5 => {
                self.sym.push('F');
                let bound = self.binder();
                self.binders += bound;
                if self.random.one_in(3) {
                    self.sym.push('U');
                }
                match self.random.below(4) {
                    0 => self.sym.push_str("KC"),
                    1 => self.sym.push_str("K12rust_call"),
                    _ => {}
                }
                for _ in 0..self.random.below(3) {
                    self.ty();
                }
                self.sym.push('E');
                if self.random.one_in(2) {
                    self.sym.push('u');
                } else {
                    self.ty();
                }
                self.binders -= bound;
            }
            6 => {
                self.sym.push('D');
                let bound = self.binder();
                self.binders += bound;
                for _ in 0..1 + self.random.below(2) {
                    self.dyn_trait();
                }
                self.sym.push('E');
                self.binders -= bound;
                self.lifetime();
            }
            7 => {
                self.sym.push('W');
                self.ty();
                self.pattern();
            }
            _ => self.path(),
        }
        self.types.push(start);
    }

    fn dyn_trait(&mut self) {
        if self.random.one_in(2) {
            self.sym.push('I');
            self.path();
            self.arguments();
        } else {
            self.path();
        }
        for _ in 0..self.random.below(3) {
            self.sym.push('p');
            self.ident();
            if self.random.one_in(4) {
                self.sym.push('K');
                self.constant();
            } else {
                self.ty();
            }
        }
    }

    fn pattern(&mut self) {
        match self.random.below(3) {
            0 => {
                self.sym.push('R');
                self.constant();
                self.constant();
            }
            1 => {
                self.sym.push('O');
                self.pattern();
                if self.random.one_in(2) {
                    self.pattern();
                }
                self.sym.push('E');
            }
            _ => self.sym.push('N'),
        }
    }

    fn hex(&mut self, bytes: &[u8]) {
        for byte in bytes {
            self.sym.push_str(&format!("{byte:02x}"));
        }
        self.sym.push('_');
    }

    fn constant(&mut self) {
        let start = self.sym.len();
        if self.backref(|g| &g.consts) {
            self.consts.push(start);
            return;
        }
        let leaf = !self.spend();
        match self.random.below(if leaf { 6 } else { 11 }) {
            0 => self.sym.push('p'),
            1 => {
                self.sym.push(char::from(b"htmyoj"[self.random.below(6)]));
                let value = match self.random.below(4) {
                    0 => 0,
                    1 => u64::MAX,
                    _ => self.random.next() % 1000,
                };
                self.sym.push_str(&format!("{value:x}_"));
            }
            2 => {
                self.sym.push(char::from(b"aslxni"[self.random.below(6)]));
                if self.random.one_in(2) {
                    self.sym.push('n');
                }
                // 17 nibbles: past 64 bits, printed as hex.
                if self.random.one_in(5) {
                    self.sym.push_str("10000000000000000_");
                } else {
                    self.sym
                        .push_str(&format!("{:x}_", self.random.next() % 100));
                }
            }
            3 => {
                self.sym.push('b');
                self.sym.push_str(["0_", "1_", "2_"][self.random.below(3)]);
            }
            4 => {
                self.sym.push('c');
                let c = ['a', '<', '\'', '"', '\u{e9}', '\u{301}', '\n'][self.random.below(7)];
                self.sym.push_str(&format!("{:x}_", u32::from(c)));
            }
            5 => {
                self.sym.push_str(["e", "Re"][self.random.below(2)]);
                let text = ["ab", "a\"b", "it's", "<", "\u{e9}\u{301}", ""][self.random.below(6)];
                self.hex(text.as_bytes());
            }
            6 => {
                self.sym.push(['R', 'Q'][self.random.below(2)]);
                self.constant();
            }
            7 | 8 => {
                self.sym.push(['A', 'T'][self.random.below(2)]);
                for _ in 0..self.random.below(3) {
                    self.constant();
                }
                self.sym.push('E');
            }
            _ => {
                self.sym.push('V');
                self.path();
                match self.random.below(3) {
                    0 => self.sym.push('U'),
                    1 => {
                        self.sym.push('T');
                        for _ in 0..self.random.below(3) {
                            self.constant();
                        }
                        self.sym.push('E');
                    }
                    _ => {
                        self.sym.push('S');
                        for _ in 0..self.random.below(3) {
                            self.disambiguator();
                            self.ident();
                            self.constant();
                        }
                        self.sym.push('E');
                    }
                }
            }
        }
        self.consts.push(start);
    }
}

fn generator(seed: u64) -> Generator {
    Generator {
        random: Random(seed),
        sym: String::new(),
        paths: Vec::new(),
        types: Vec::new(),
        consts: Vec::new(),
        binders: 0,
        budget: 0,
    }
}

#[test]
fn generated_symbols_match_the_reference() {
    let mut generator = generator(0x0bad_c0de_1234_5678);
    let mut keys = crate::group::Keys::default();
    let mut fast = 0;
    let cases = 200_000;
    for case in 0..cases {
        let raw = generator.symbol();
        fast += usize::from(handled(&raw));
        assert_eq!(keys.key(&raw), reference_key(&raw), "case {case}: {raw}");
    }
    // Most generated symbols are what rustc could write; the fast path must
    // take them rather than fall back.
    assert!(
        fast > cases / 2,
        "only {fast} of {cases} took the fast path"
    );
}

#[test]
fn broken_symbols_never_panic_and_match_the_reference() {
    const BYTES: &[u8] = b"_0123456789abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ.<>{}#$";
    let mut generator = generator(0x1357_9bdf_2468_ace0);
    let mut keys = crate::group::Keys::default();
    for case in 0..200_000 {
        let mut raw = generator.symbol().into_bytes();
        for _ in 0..1 + generator.random.below(3) {
            let at = 2 + generator.random.below(raw.len().saturating_sub(1).max(1));
            let byte = BYTES[generator.random.below(BYTES.len())];
            match generator.random.below(4) {
                0 => raw.truncate(at.min(raw.len())),
                1 => raw.insert(at.min(raw.len()), byte),
                2 if at < raw.len() => {
                    raw.remove(at);
                }
                _ if at < raw.len() => raw[at] = byte,
                _ => {}
            }
        }
        let raw = String::from_utf8(raw).expect("ASCII");
        assert_eq!(keys.key(&raw), reference_key(&raw), "case {case}: {raw}");
    }
}

#[test]
fn deep_and_long_symbols_match_the_reference() {
    // Nesting near the reference's depth limit, and backrefs whose output
    // doubles at every level until its size limit.
    for depth in [10, 240, 249, 250, 251, 499, 500, 501, 1000] {
        let nested = format!("_R{}Cs_1m{}", "I".repeat(depth), "hE".repeat(depth));
        assert_same_key(&nested);
        let types = format!("_RINvCs_1m1f{}h{}E", "A".repeat(depth), "j1_".repeat(depth));
        assert_same_key(&types);
    }
    // A target printed again through a backref inside a left-out list is
    // not parsed again; its depth still counts, also when it holds such
    // backrefs itself. The reference's error stays inside the backref.
    for wrap in (230..=260).step_by(3) {
        let mut sym = "NvINvCs_1m1f".to_owned();
        let deep = sym.len();
        sym.push_str(&format!("{}h{}", "A".repeat(240), "j1_".repeat(240)));
        let pair = sym.len();
        sym.push_str(&format!("TB{0}B{0}E", base62(deep as u64)));
        sym.push_str(&format!("TB{}E", base62(pair as u64)));
        sym.push_str(&format!(
            "{}TB{}E{}E1g",
            "A".repeat(wrap),
            base62(pair as u64),
            "j1_".repeat(wrap)
        ));
        assert_same_key(&format!("_R{sym}"));
    }
    for levels in [5, 15, 18, 19, 20, 21, 25] {
        let mut sym = "INvCs_1m1f".to_owned();
        let mut previous = sym.len();
        sym.push_str("ThE");
        for _ in 0..levels {
            let start = sym.len();
            sym.push_str(&format!("TB{0}B{0}E", base62(previous as u64)));
            previous = start;
        }
        sym.push('E');
        assert_same_key(&format!("_R{sym}"));
    }
}

/// Checks every line of a symbol list from a real executable and counts the
/// v0 and the legacy symbols. Returns the v0 symbols that fell back although
/// the reference demangles them (it rejects, for example, the Mach-O
/// thread-local `..$tlv$init`).
fn check_list(list: &str) -> (usize, usize, Vec<&str>) {
    let mut keys = crate::group::Keys::default();
    let (mut v0, mut legacy, mut fell_back) = (0, 0, Vec::new());
    for raw in list.lines().filter(|line| !line.is_empty()) {
        assert_eq!(keys.key(raw), reference_key(raw), "{raw}");
        if raw.starts_with("_R") {
            v0 += 1;
            if !handled(raw) && rustc_demangle::try_demangle(raw).is_ok() {
                fell_back.push(raw);
            }
        } else if raw.starts_with("_ZN") {
            legacy += 1;
        }
    }
    (v0, legacy, fell_back)
}

#[test]
fn symbol_lists_of_real_executables_match_the_reference() {
    let v0 = check_list(include_str!("../../../tests/fixtures/symbols-v0.txt"));
    let legacy = check_list(include_str!("../../../tests/fixtures/symbols-legacy.txt"));
    // rustc 1.100.1 on x86_64 Linux, this crate built with each mangling.
    // The standard library comes precompiled in v0, so both lists have v0.
    assert!(v0.0 > 1_000 && v0.1 == 0, "{v0:?}");
    assert!(legacy.0 > 500 && legacy.1 > 500, "{legacy:?}");
    // No real symbol here needs the fallback.
    assert!(v0.2.is_empty() && legacy.2.is_empty(), "{v0:?} {legacy:?}");
}

/// A program that instantiates much of the standard library: collections,
/// formatting, closures, trait objects with bindings and higher-ranked
/// lifetimes, const generics of every stable kind, impls on arrays,
/// tuples, references and function pointers.
const PROGRAM: &str = r#"
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::fmt::Debug;
use std::hint::black_box;

trait Tr { fn go(&self) -> usize; }
impl<T: Debug, const N: usize> Tr for [T; N] { fn go(&self) -> usize { format!("{self:?}").len() } }
impl<A: Debug, B: Debug> Tr for (A, B) { fn go(&self) -> usize { format!("{self:?}").len() } }
impl<T: Tr + ?Sized> Tr for &T { fn go(&self) -> usize { (**self).go() + 1 } }
impl Tr for fn(u8) -> u16 { fn go(&self) -> usize { usize::from(self(3)) } }
impl Tr for for<'a> fn(&'a str) -> &'a str { fn go(&self) -> usize { self("ab").len() } }
impl Tr for dyn Fn(&u8) -> u8 { fn go(&self) -> usize { usize::from(self(&4)) } }
impl<T> Tr for dyn Iterator<Item = T> { fn go(&self) -> usize { 7 } }
impl Tr for *const u8 { fn go(&self) -> usize { 8 } }

struct Grid<T, const W: usize, const H: usize>([[T; W]; H]);
impl<T: Copy + Default + Into<u64>, const W: usize, const H: usize> Grid<T, W, H> {
    #[inline(never)]
    fn sum(&self) -> u64 { self.0.iter().flatten().map(|&x| x.into()).sum() }
}

#[inline(never)]
fn tagged<const C: char, const B: bool, const I: i32>() -> String { format!("{C}{B}{I}") }

#[inline(never)]
fn apply<F: FnOnce(u32) -> u32>(f: F, x: u32) -> u32 { f(black_box(x)) }

#[inline(never)]
fn boxed<'a>(n: u32) -> Box<dyn Fn(&u32) -> u32 + 'a> { Box::new(move |x| x + n) }

fn main() {
    let mut words: HashMap<String, Vec<u32>> = HashMap::new();
    let mut tree: BTreeMap<(u8, i64), String> = BTreeMap::new();
    let mut seen: HashSet<char> = HashSet::new();
    let mut queue: VecDeque<Box<dyn Tr>> = VecDeque::new();
    for (i, word) in std::env::args().chain(["a".into(), "bc".into()]).enumerate() {
        words.entry(word.clone()).or_default().push(i as u32);
        tree.insert((i as u8, -(i as i64)), word.to_uppercase());
        seen.extend(word.chars());
    }
    queue.push_back(Box::new([1u8, 2, 3]));
    queue.push_back(Box::new(("x", 2.5f64)));
    let f: fn(u8) -> u16 = |x| u16::from(x) * 2;
    queue.push_back(Box::new(f));
    let g: for<'a> fn(&'a str) -> &'a str = |s| s;
    queue.push_back(Box::new(g));
    queue.push_back(Box::new(black_box(&0u8 as *const u8)));
    let h: &dyn Fn(&u8) -> u8 = &|x| x + 1;
    let it: &dyn Iterator<Item = u8> = &std::iter::empty();
    let total: usize = queue.iter().map(|t| t.go()).sum::<usize>() + h.go() + it.go() + (&&[0i8; 2]).go();
    let grid = Grid::<u16, 3, 2>([[1, 2, 3], [4, 5, 6]]);
    let threads: Vec<_> = (0..2u32)
        .map(|i| std::thread::spawn(move || apply(|x| x * i, 7) + boxed(i)(&1)))
        .collect();
    let joined: u32 = threads.into_iter().map(|t| t.join().unwrap()).sum();
    let mut sorted: Vec<_> = words.into_iter().collect();
    sorted.sort_by(|a, b| a.0.cmp(&b.0));
    println!(
        "{total} {} {} {sorted:?} {tree:?} {} {joined} {}",
        grid.sum(),
        tagged::<'<', true, -3>(),
        seen.len(),
        tagged::<'é', false, 9>(),
    );
}
"#;

fn build(dir: &Path, mangling: &str) -> std::path::PathBuf {
    let source = dir.join("std_heavy.rs");
    std::fs::write(&source, PROGRAM).expect("write source");
    let output = dir.join(format!("std_heavy_{mangling}"));
    let rustc = std::env::var("RUSTC").unwrap_or_else(|_| "rustc".to_owned());
    let status = Command::new(rustc)
        .args(["--edition", "2024", "--crate-name", "app", "-C"])
        .arg(format!("symbol-mangling-version={mangling}"))
        // Recent rustc keeps `legacy` behind `-Z unstable-options`.
        .args(if mangling == "legacy" {
            &["-Z", "unstable-options"][..]
        } else {
            &[]
        })
        .env("RUSTC_BOOTSTRAP", "1")
        .arg("-o")
        .arg(&output)
        .arg(&source)
        .env_remove("RUSTFLAGS")
        .status()
        .expect("run rustc");
    assert!(status.success(), "rustc failed");
    output
}

/// Every symbol name in the file, as `text_section` reads it.
fn symbol_names(path: &Path) -> Vec<String> {
    let data = std::fs::read(path).expect("read the executable");
    let file = object::File::parse(&*data).expect("parse");
    let macho = file.format() == object::BinaryFormat::MachO;
    let mut names: Vec<String> = file
        .symbols()
        .chain(file.dynamic_symbols())
        .filter_map(|symbol| symbol.name().ok().map(str::to_owned))
        .filter(|name| !name.is_empty())
        .map(|name| match name.strip_prefix('_') {
            Some(rest) if macho => rest.to_owned(),
            _ => name,
        })
        .collect();
    names.sort();
    names.dedup();
    names
}

#[test]
fn every_symbol_of_a_program_built_both_ways_matches_the_reference() {
    if cfg!(windows) {
        // The executable keeps no symbol names; the PDB names are not
        // mangled and never reach this printer.
        return;
    }
    let dir = std::env::temp_dir().join(format!("mono-watch-v0-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("temp dir");
    let mut counts = Vec::new();
    for mangling in ["v0", "legacy"] {
        let names = symbol_names(&build(&dir, mangling));
        let list = names.join("\n");
        let (v0, legacy, fell_back) = check_list(&list);
        // Only `tagged::<'<', ..>`: a `<` in a char constant would unbalance
        // the list the stripper removes, so it takes `rustc-demangle`.
        assert!(
            fell_back.iter().all(|raw| raw.contains("Kc3c_")),
            "{fell_back:?}"
        );
        counts.push((mangling, names.len(), v0, legacy, fell_back.len()));
    }
    let _ = std::fs::remove_dir_all(&dir);
    eprintln!("(mangling, symbols, v0, legacy): {counts:?}");
    // The precompiled standard library of a recent rustc is v0; the
    // program's own functions follow the flag.
    assert!(counts[0].2 > 500, "{counts:?}");
    assert!(counts[1].3 > 100, "{counts:?}");
}

#[test]
fn doubling_backrefs_in_written_text_stop_at_the_size_limit() {
    // rustc-demangle's `demangle_exponential_explosion`, in an impl's
    // `Self` type, which is written: every `B..E` doubles the output. At 40
    // levels the whole text would be terabytes; both sides must stop at
    // the size limit instead.
    for levels in [6, 20, 26, 40] {
        let mut sym = format!("MC0{}p", "T".repeat(levels));
        for k in 0..levels {
            sym.push_str(&format!("B{}E", base62((3 + levels - k) as u64)));
        }
        let raw = format!("_R{sym}");
        assert_same_key(&raw);
        // Past the limit (2^20 copies of `_` and more) the fast path must
        // give up rather than finish; a hang is left to the test timeout.
        assert_eq!(handled(&raw), levels < 20, "{levels} levels");
    }
}

#[test]
fn a_path_reused_in_a_value_counts_its_double_colons() {
    // A path first printed as a type argument (`a<>`), then through
    // backrefs inside const values (`a::<>`): the size near the limit must
    // count the longer form.
    for levels in 8..=16 {
        let mut sym = "INvCs_1m1f".to_owned();
        let path = sym.len();
        sym.push_str(&format!("{}C1a{}", "I".repeat(60), "E".repeat(60)));
        sym.push_str(&format!("NvB{}1b", base62(path as u64)));
        // Const arguments, each a tuple of two copies of the one before.
        sym.push('K');
        let mut previous = sym.len();
        sym.push_str(&format!("TVB{}UE", base62(path as u64)));
        for _ in 0..levels {
            sym.push('K');
            let start = sym.len();
            sym.push_str(&format!("TB{0}B{0}E", base62(previous as u64)));
            previous = start;
        }
        sym.push('E');
        assert_same_key(&format!("_R{sym}"));
    }
}
