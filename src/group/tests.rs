use super::{crate_of, group_key, normalize};
use crate::test_support::rng::Rng;

// Real symbols from rustc 1.100.1 (aarch64-apple-darwin) for one small
// program built twice: `-C symbol-mangling-version=v0` and `=legacy`.
const PAIRS: &[(&str, &str, &str)] = &[
    (
        "_RINvCsVq7X8N0gnP_1m3gfnhEB2_",
        "_ZN1m3gfn17h0bdf433eb6464b2cE",
        "m::gfn",
    ),
    (
        "_RNvMCsVq7X8N0gnP_1mINtB2_3BarhE3getB2_",
        "_ZN1m12Bar$LT$T$GT$3get17h07246d6d4249d772E",
        "m::Bar::get",
    ),
    (
        "_RNvXs_CsVq7X8N0gnP_1mINtB4_3BarhENtB4_2Tr3runB4_",
        "_ZN41_$LT$m..Bar$LT$T$GT$$u20$as$u20$m..Tr$GT$3run17h76e6d08157c89524E",
        "<m::Bar as m::Tr>::run",
    ),
    (
        "_RNCINvCsVq7X8N0gnP_1m3gfnhE0B4_",
        "_ZN1m3gfn28_$u7b$$u7b$closure$u7d$$u7d$17h57b7401ad23158c0E",
        "m::gfn::{closure}",
    ),
    // The body of `async fn af<T>` is a closure in both manglings.
    (
        "_RNCINvCsVq7X8N0gnP_1m2afhE0B4_",
        "_ZN1m2af28_$u7b$$u7b$closure$u7d$$u7d$17h05c75041e99823b0E",
        "m::af::{closure}",
    ),
];

#[test]
fn v0_and_legacy_agree_except_for_closure_ordinals() {
    for &(v0, legacy, key) in PAIRS {
        let v0_key = if key.ends_with("{closure}") {
            key.replace("{closure}", "{closure#0}")
        } else {
            key.to_owned()
        };
        assert_eq!(group_key(v0), v0_key, "v0 {v0}");
        assert_eq!(group_key(legacy), key, "legacy {legacy}");
    }
}

#[test]
fn copies_of_one_generic_function_share_a_key() {
    assert_eq!(
        group_key("_RINvCsVq7X8N0gnP_1m3gfnhEB2_"),
        group_key("_RINvCsVq7X8N0gnP_1m3gfnmEB2_"),
    );
    assert_eq!(
        group_key("_RNvXs_CsVq7X8N0gnP_1mINtB4_3BarhENtB4_2Tr3runB4_"),
        group_key("_RNvXs_CsVq7X8N0gnP_1mINtB4_3BartENtB4_2Tr3runB4_"),
    );
}

#[test]
fn type_arguments_are_removed_with_nesting_and_arrows() {
    assert_eq!(normalize("a::Vec<u8>::push"), "a::Vec::push");
    assert_eq!(normalize("a::f::<b::C<u8>, fn(u8) -> u16>"), "a::f");
    assert_eq!(
        normalize("<a::Map<K, a::Vec<V>> as b::Tr<u8>>::go"),
        "<a::Map as b::Tr>::go"
    );
    assert_eq!(
        normalize("<&mut a::S<T> as b::Tr>::go"),
        "<&mut a::S as b::Tr>::go"
    );
    assert_eq!(normalize("<a::S<u8>>::new"), "a::S::new");
    assert_eq!(normalize("a::<>::f"), "a::f");
    assert_eq!(normalize("a:<:><u8>"), "a");
    assert_eq!(
        normalize("<m::A <as> core::Trait>::f"),
        "<m::A as core::Trait>::f"
    );
}

#[test]
fn only_closure_markers_keep_their_index() {
    assert_eq!(normalize("a::f::{closure#12}"), "a::f::{closure#12}");
    assert_eq!(normalize("a::f::{{closure}}"), "a::f::{closure}");
    assert_eq!(
        normalize("<a::S as b::Tr>::go::{shim:vtable#0}"),
        "<a::S as b::Tr>::go::{shim:vtable}"
    );
    assert_eq!(normalize("a::f#3x"), "a::f#3x");
}

#[test]
fn foreign_symbols_are_kept() {
    assert_eq!(group_key("memcpy"), "memcpy");
}

#[test]
fn crate_is_the_first_segment_and_std_is_folded() {
    assert_eq!(crate_of("<m::Bar as m::Tr>::run"), "m");
    assert_eq!(crate_of("alloc::vec::Vec::push"), "std");
    assert_eq!(crate_of("<&mut core::x::S as b::Tr>::go"), "std");
    assert_eq!(crate_of("memcpy"), "memcpy");
    assert_eq!(
        crate_of("<&mut dyn mine::Sink as core::fmt::Write>::write_str"),
        "mine"
    );
    assert_eq!(crate_of("<u8 as mine::Tr>::run"), "mine");
    assert_eq!(crate_of("<[u8] as mine::Tr>::run"), "mine");
    assert_eq!(crate_of("<&str as mine::Tr>::run"), "mine");
    assert_eq!(crate_of("<mine::S<fn() -> u8> as core::Tr>::f"), "mine");
    assert_eq!(crate_of("<*const dyn a::X as b::Y>::f"), "a");
    assert_eq!(crate_of("[mine::Seat; 2]::map"), "std");
    assert_eq!(crate_of("[u8]::len"), "std");
    assert_eq!(crate_of("<(mine::A, u8) as other::Tr>::f"), "mine");
    assert_eq!(crate_of("<(u8, mine::A) as other::Tr>::f"), "other");
}

fn legacy(ident: &str) -> String {
    format!("_ZN{}{ident}17h0123456789abcdefE", ident.len())
}

#[test]
fn deeply_nested_brackets_neither_overflow_the_stack_nor_take_quadratic_time() {
    let depth = 200_000;
    let ident = format!("{}x{}", "$LT$".repeat(depth), "$GT$".repeat(depth));
    let start = std::time::Instant::now();
    let key = group_key(&legacy(&ident));
    assert_eq!(key, "x");
    assert!(
        start.elapsed() < std::time::Duration::from_secs(5),
        "{:?}",
        start.elapsed()
    );
}

#[test]
fn unbalanced_brackets_are_kept_as_written() {
    assert_eq!(normalize("a::f<b"), "a::f<b");
    assert_eq!(normalize("a::f>b"), "a::f>b");
}

#[test]
fn c_and_msvc_runtime_symbols_keep_their_names() {
    for raw in [
        "memcpy",
        "_set_app_type",
        "__scrt_common_main_seh",
        "`__scrt_common_main_seh'::`1'::filt$0",
    ] {
        assert_eq!(group_key(raw), raw);
    }
}

#[test]
fn readable_names_with_type_arguments_group_like_demangled_ones() {
    assert_eq!(
        group_key("app::widen::<u8>"),
        group_key("app::widen::<u32>")
    );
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
        let key = group_key(&name);
        let _ = crate_of(&key);
        let _ = crate_of(&name);
    }
}

/// The one-pass brace normalization agrees with the reference on runs of
/// braces, `#` with and without digits,
/// and characters of more than one byte.
#[test]
fn brace_normalization_matches_the_reference() {
    const PIECES: [&str; 12] = [
        "{",
        "}",
        "{{",
        "}}",
        "#",
        "#0",
        "#12",
        "closure",
        "shim:vtable",
        "::",
        "é",
        "a",
    ];
    let mut rng = Rng(7);
    for _ in 0..200_000 {
        let mut name = String::new();
        for _ in 0..rng.below(12) {
            name.push_str(PIECES[rng.below(PIECES.len())]);
        }
        assert_eq!(
            super::normalize(&name),
            crate::reference::normalize(&name),
            "{name:?}"
        );
    }
}

/// Long runs of braces, odd and even, with `#<digits>` at their edges.
#[test]
fn long_brace_runs_match_the_reference() {
    for n in 1..40 {
        let open = "{".repeat(n);
        let close = "}".repeat(n);
        for name in [
            format!("a::{open}closure#{n}{close}"),
            format!("{open}#{close}x{close}"),
            format!("b{open}shim:vtable#0{close}#7{open}"),
        ] {
            assert_eq!(
                super::normalize(&name),
                crate::reference::normalize(&name),
                "{name:?}"
            );
        }
    }
}

#[test]
fn nested_discarded_brackets_match_the_reference() {
    for depth in [1, 2, 31, 512] {
        let open = "<".repeat(depth);
        let close = ">".repeat(depth);
        let empty = "<>".repeat(depth);
        for name in [
            format!("{open}:{close}{empty}"),
            format!("{open}é{close}::<u8><u16>::f"),
            format!("<{open}a::T{close} as b::Trait>::f::<u8><u16>"),
            format!("<{open}a{close} as b::<C>>::{empty}m"),
            format!("<a as {open}b::C{close}>::f::<fn() -> u8>"),
            format!("{open}{empty}"),
        ] {
            assert_eq!(
                normalize(&name),
                crate::reference::normalize(&name),
                "{name:?}"
            );
        }
    }
}

#[test]
fn grouping_revision_one_keeps_generic_and_closure_membership() {
    use std::borrow::Cow;

    use crate::analysis::{Function, SizeSource, TextSection, group_functions};

    let [first, _, _, closure, ..] = PAIRS else {
        panic!("symbol fixtures are missing");
    };
    let names = [
        first.0,
        first.1,
        "_RINvCsVq7X8N0gnP_1m3gfnmEB2_",
        closure.0,
        closure.1,
    ];
    let functions = names
        .iter()
        .enumerate()
        .map(|(index, &name)| Function {
            name: Cow::Borrowed(name),
            address: index as u64 * 10,
            size: 10,
        })
        .collect();
    let analysis = group_functions(
        TextSection {
            name: ".text".into(),
            bytes: 50,
            size_source: SizeSource::SymbolSize,
            functions,
        },
        100,
    );
    assert_eq!(analysis.grouping_rules, Some(1));
    let groups: Vec<_> = analysis
        .groups
        .iter()
        .map(|g| (g.key.as_str(), g.crate_name.as_str(), g.copies, g.bytes))
        .collect();
    assert_eq!(
        groups,
        [
            ("m::gfn", "m", 3, 30),
            ("m::gfn::{closure#0}", "m", 1, 10),
            ("m::gfn::{closure}", "m", 1, 10),
        ]
    );
}
