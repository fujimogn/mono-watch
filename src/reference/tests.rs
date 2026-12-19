//! The faster code against the reference: random names, awkward strings,
//! and every function of a real executable (this test binary).

use super::{group, group_key, json, normalize, text_section};
use crate::read::{Analysis, Group};
use crate::record::Record;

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

    fn text(&mut self, pieces: &[&str], longest: usize) -> String {
        let length = self.below(longest + 1);
        (0..length)
            .map(|_| pieces[self.below(pieces.len())])
            .collect()
    }
}

/// Every character the normalizer treats specially, plus words that form
/// ` as `, `::`, `->`, closures, shims and non-ASCII identifiers.
const NAME_PIECES: &[&str] = &[
    "<",
    ">",
    "-",
    "->",
    ":",
    "::",
    "{",
    "}",
    "{{",
    "}}",
    "#",
    "#0",
    "#12",
    "0",
    "7",
    " ",
    " as ",
    "as",
    "a",
    "Z",
    "_",
    "&",
    "*",
    "(",
    ")",
    "[",
    "]",
    ",",
    ";",
    "mut ",
    "dyn ",
    "{closure#0}",
    "{shim:vtable#0}",
    "é",
    "日本",
    "ß",
    "\u{1F600}",
    "$",
];

#[test]
fn normalize_matches_the_reference_on_random_names() {
    let mut random = Random(0x9e37_79b9_7f4a_7c15);
    for case in 0..200_000 {
        let name = random.text(NAME_PIECES, 24);
        assert_eq!(
            crate::group::normalize(&name),
            normalize(&name),
            "case {case}: {name:?}"
        );
    }
}

#[test]
fn one_keys_reused_for_many_names_matches_the_reference() {
    // Long names, short names and mangled ones in a row: a buffer left over
    // from the previous name must never leak into the next key.
    const MANGLED: &[&str] = &[
        "_RINvCsVq7X8N0gnP_1m3gfnhEB2_",
        "_ZN1m12Bar$LT$T$GT$3get17h07246d6d4249d772E",
        "_RNCINvCsVq7X8N0gnP_1m3gfnhE0B4_",
    ];
    let mut random = Random(0x5151_5151_dead_beef);
    let mut keys = crate::group::Keys::default();
    for case in 0..50_000 {
        let name = if case % 7 == 0 {
            MANGLED[random.below(MANGLED.len())].to_owned()
        } else {
            random.text(NAME_PIECES, 1 + case % 40)
        };
        assert_eq!(keys.key(&name), group_key(&name), "case {case}: {name:?}");
    }
}

#[test]
fn group_key_matches_the_reference_on_real_symbol_shapes() {
    // Demangled and readable inputs both go through the same path.
    for raw in [
        "_RINvCsVq7X8N0gnP_1m3gfnhEB2_",
        "_ZN1m12Bar$LT$T$GT$3get17h07246d6d4249d772E",
        "app::widen<u8>",
        "app::f<tuple$<u8,u32> >",
        "memcpy",
        "",
    ] {
        assert_eq!(crate::group::group_key(raw), group_key(raw), "{raw}");
    }
}

#[test]
fn this_test_binary_reads_and_groups_as_before() {
    let path = std::env::current_exe().expect("test binary");
    let data = std::fs::read(&path).expect("read the test binary");
    if crate::read::pe_pdb_path(&data).expect("CodeView").is_some() {
        // A Windows test binary keeps its symbols in the PDB; the reference
        // here covers ELF and Mach-O, and the PDB path shares the grouping.
        return;
    }
    let before = text_section(&data).expect("reference text section");
    let after = crate::read::text_section(&data).expect("text section");
    assert_eq!(after, before);
    assert!(before.functions.len() > 1_000, "a real executable");
    let differing: Vec<&str> = before
        .functions
        .iter()
        .map(|f| f.name.as_str())
        .filter(|name| crate::group::group_key(name) != group_key(name))
        .collect();
    assert!(differing.is_empty(), "keys differ for {differing:?}");
    let analysis = crate::analyze(&data).expect("analyze");
    assert_eq!(analysis, group(before, data.len() as u64));
    let record = record("test", analysis);
    assert_eq!(record.to_json_string(), json(&record));
}

/// Characters JSON must escape, the ones it must not, and separators that
/// some encoders escape but `serde_json` does not.
const STRING_PIECES: &[&str] = &[
    "\"",
    "\\",
    "/",
    "\n",
    "\r",
    "\t",
    "\u{0}",
    "\u{1}",
    "\u{8}",
    "\u{c}",
    "\u{1f}",
    "\u{7f}",
    "\u{80}",
    "\u{2028}",
    "\u{2029}",
    "\u{feff}",
    "é",
    "日本",
    "\u{1F600}",
    "a",
    " ",
    "<",
    ">",
    "{",
    "}",
    ":",
    ",",
];

#[test]
fn json_matches_the_value_output_on_awkward_strings() {
    let mut random = Random(0x0123_4567_89ab_cdef);
    for case in 0..20_000 {
        let mut text = || random.text(STRING_PIECES, 12);
        let groups: Vec<Group> = (0..3)
            .map(|i| Group {
                key: text(),
                crate_name: text(),
                copies: i + 1,
                bytes: (i + 1) * 10,
            })
            .collect();
        let analysis = Analysis {
            section: text(),
            size_source: None,
            text_bytes: u64::MAX,
            file_bytes: 0,
            counted_bytes: 60,
            groups,
        };
        let mut record = record(&text(), analysis);
        record.conditions.triple = text();
        record.conditions.rustc = text();
        record.conditions.build_conditions = text();
        record.commit = text();
        assert_eq!(record.to_json_string(), json(&record), "case {case}");
    }
    // No group at all is an empty array.
    let empty = record(
        "x",
        Analysis {
            section: ".text".to_owned(),
            size_source: None,
            text_bytes: 0,
            file_bytes: 0,
            counted_bytes: 0,
            groups: Vec::new(),
        },
    );
    assert_eq!(empty.to_json_string(), json(&empty));
}

fn record(name: &str, analysis: Analysis) -> Record {
    Record::new(
        crate::Conditions::new(
            name,
            "x86_64-unknown-linux-gnu",
            "1.100.1",
            "profile=release\n",
        ),
        "0123456789abcdef",
        analysis,
    )
}
