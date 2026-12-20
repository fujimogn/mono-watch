use super::fixture::{Sym, elf, elf_for, macho};
use super::{analyze, text_section};

const V0_U8: &str = "_RINvCsVq7X8N0gnP_1m3gfnhEB2_";
const V0_U32: &str = "_RINvCsVq7X8N0gnP_1m3gfnmEB2_";
const V0_MAIN: &str = "_RNvCsVq7X8N0gnP_1m4main";

fn sizes(data: &[u8]) -> Vec<(String, u64)> {
    text_section(data)
        .expect("text section")
        .functions
        .into_iter()
        .map(|f| (f.name.into_owned(), f.size))
        .collect()
}

#[test]
fn elf_uses_symbol_sizes_and_leaves_the_rest_unattributed() {
    let symbols: &[Sym] = &[
        (V0_U8.as_bytes(), 0, 40, true, true),
        (V0_U32.as_bytes(), 64, 48, true, true),
        (b"alias", 64, 48, true, true),
        (V0_MAIN.as_bytes(), 128, 100, true, true),
        (b"table", 0, 8, false, false),
        (b"other_section_text", 16, 8, true, false),
    ];
    let data = elf(256, symbols);
    assert_eq!(
        sizes(&data),
        [
            (V0_U8.to_owned(), 40),
            (V0_U32.to_owned(), 48),
            (V0_MAIN.to_owned(), 100)
        ]
    );
    let analysis = analyze(&data).expect("analyze");
    assert_eq!(analysis.section, ".text");
    assert_eq!(analysis.text_bytes, 256);
    assert_eq!(analysis.counted_bytes, 188);
    assert_eq!(analysis.unattributed_bytes(), 68);
    let generic = analysis
        .groups
        .iter()
        .find(|g| g.key == "m::gfn")
        .expect("gfn");
    assert_eq!((generic.copies, generic.bytes), (2, 88));
}

#[test]
fn macho_sizes_run_to_the_next_symbol_and_labels_are_not_counted() {
    let symbols: &[Sym] = &[
        (V0_U8.as_bytes(), 0, 0, true, true),
        (b"ltmp0", 40, 0, false, true),
        (V0_U32.as_bytes(), 64, 0, true, true),
        (b"GCC_except_table3", 100, 0, false, true),
        (V0_MAIN.as_bytes(), 128, 0, true, true),
        (b"other_section", 8, 0, false, false),
    ];
    let data = macho(256, symbols);
    assert_eq!(
        sizes(&data),
        [
            (V0_U8.to_owned(), 40),
            (V0_U32.to_owned(), 36),
            (V0_MAIN.to_owned(), 128)
        ]
    );
    let analysis = analyze(&data).expect("analyze");
    assert_eq!(analysis.section, "__text");
    assert_eq!(analysis.counted_bytes + analysis.unattributed_bytes(), 256);
    assert_eq!(analysis.unattributed_bytes(), 52);
}

#[test]
fn stripped_files_give_a_reason() {
    let data = elf(64, &[(b"table", 0, 8, false, false)]);
    let error = analyze(&data).expect_err("no functions");
    assert!(
        error.kind() == crate::ErrorKind::NoFunctionSymbols,
        "{error}"
    );
    assert!(error.to_string().contains("no function symbols"), "{error}");
    assert!(
        analyze(b"not an object")
            .expect_err("garbage")
            .to_string()
            .starts_with("cannot parse")
    );
}

#[test]
fn macho_aliases_at_one_address_are_counted_once_and_labels_do_not_hide_functions() {
    let symbols: &[Sym] = &[
        (b"Ltmp0", 0, 0, false, true),
        (V0_U8.as_bytes(), 0, 0, true, true),
        (V0_U32.as_bytes(), 64, 0, true, true),
        (b"zz_alias", 64, 0, true, true),
        (V0_MAIN.as_bytes(), 128, 0, true, true),
    ];
    let data = macho(256, symbols);
    assert_eq!(
        sizes(&data),
        [
            (V0_U8.to_owned(), 64),
            (V0_U32.to_owned(), 64),
            (V0_MAIN.to_owned(), 128)
        ]
    );
    let analysis = analyze(&data).expect("analyze");
    assert_eq!(analysis.counted_bytes, 256);
}

#[test]
fn elf_sizes_stop_at_the_next_symbol_and_the_section_end() {
    let symbols: &[Sym] = &[
        (V0_MAIN.as_bytes(), 0, 300, true, true),
        (V0_U8.as_bytes(), 200, u64::MAX, true, true),
    ];
    let data = elf(256, symbols);
    assert_eq!(
        sizes(&data),
        [(V0_MAIN.to_owned(), 200), (V0_U8.to_owned(), 56)]
    );
    let analysis = analyze(&data).expect("analyze");
    let grouped: u64 = analysis.groups.iter().map(|g| g.bytes).sum();
    assert_eq!(grouped, analysis.counted_bytes);
    assert_eq!(analysis.counted_bytes + analysis.unattributed_bytes(), 256);
}

/// Overwrites the address and size of the ELF `.text` section header.
fn patch_elf_text(data: &mut [u8], address: u64, size: u64) {
    let sh_off = usize::try_from(u64::from_le_bytes(
        data[40..48].try_into().expect("8 bytes"),
    ))
    .expect("offset");
    let text = sh_off + 64;
    data[text + 16..text + 24].copy_from_slice(&address.to_le_bytes());
    data[text + 32..text + 40].copy_from_slice(&size.to_le_bytes());
}

#[test]
fn a_section_that_wraps_the_address_space_is_an_error_not_a_panic() {
    let mut data = elf(64, &[(V0_MAIN.as_bytes(), 0, 8, true, true)]);
    patch_elf_text(&mut data, u64::MAX - 8, 64);
    let error = analyze(&data).expect_err("wrapping section");
    assert!(error.to_string().contains(".text"), "{error}");
}

#[test]
fn a_symbol_name_that_is_not_utf8_still_counts_and_still_ends_the_previous_one() {
    let symbols: &[Sym] = &[
        (V0_MAIN.as_bytes(), 0, 0, true, true),
        (b"bad\xffname", 64, 0, true, true),
    ];
    let data = macho(128, symbols);
    assert_eq!(
        sizes(&data),
        [(V0_MAIN.to_owned(), 64), ("bad\u{fffd}name".to_owned(), 64)]
    );
}

#[test]
fn many_copies_of_one_function_and_zero_size_symbols() {
    let names: Vec<String> = (0..5_000)
        .map(|i| format!("_ZN1m3gfn17h{i:016x}E"))
        .collect();
    let mut symbols: Vec<Sym> = names
        .iter()
        .enumerate()
        .map(|(i, name)| {
            let name: &'static [u8] = Box::leak(name.clone().into_bytes().into_boxed_slice());
            (name, 16 * i as u64, 16, true, true)
        })
        .collect();
    symbols.push((b"empty", 16 * 5_000, 0, true, true));
    let data = elf(16 * 5_000 + 16, &symbols);
    let analysis = analyze(&data).expect("analyze");
    assert_eq!(analysis.groups.len(), 1);
    assert_eq!(
        (analysis.groups[0].copies, analysis.groups[0].bytes),
        (5_000, 80_000)
    );
    assert_eq!(analysis.unattributed_bytes(), 16);
}

#[test]
fn the_pdb_is_looked_for_where_cargo_writes_it() {
    let found = super::pdb_candidates(
        "C:/build/my-app.pdb",
        std::path::Path::new("out/my-app.exe"),
    );
    let expected: Vec<std::path::PathBuf> =
        ["C:/build/my-app.pdb", "out/my-app.pdb", "out/my_app.pdb"]
            .iter()
            .map(std::path::PathBuf::from)
            .collect();
    assert_eq!(found, expected);
    // A name without `-` is not tried twice.
    assert_eq!(
        super::pdb_candidates("app.pdb", std::path::Path::new("app.exe")).len(),
        2
    );
}

#[test]
fn a_name_that_is_not_utf8_is_kept_with_the_bad_bytes_replaced() {
    // ELF: the lossy path; the function still counts under its own name.
    let symbols: &[Sym] = &[
        (b"bad\xffname", 0, 40, true, true),
        (V0_MAIN.as_bytes(), 64, 100, true, true),
    ];
    assert_eq!(
        sizes(&elf(256, symbols)),
        [
            ("bad\u{fffd}name".to_owned(), 40),
            (V0_MAIN.to_owned(), 100)
        ]
    );
    // Mach-O: the copied name still loses its leading `_`.
    let symbols: &[Sym] = &[
        (b"bad\xffname", 0, 0, true, true),
        (V0_MAIN.as_bytes(), 64, 0, true, true),
    ];
    assert_eq!(
        sizes(&macho(256, symbols)),
        [
            ("bad\u{fffd}name".to_owned(), 64),
            (V0_MAIN.to_owned(), 192)
        ]
    );
}

#[test]
fn each_format_names_where_its_sizes_come_from() {
    let symbols: &[Sym] = &[(V0_MAIN.as_bytes(), 0, 16, true, true)];
    assert_eq!(
        analyze(&elf(64, symbols)).expect("elf").size_source,
        Some(super::SizeSource::SymbolSize)
    );
    assert_eq!(
        analyze(&macho(64, symbols)).expect("macho").size_source,
        Some(super::SizeSource::NextSymbol)
    );
}

/// `Display` is the error's own step; the cause is its source, and
/// `report` joins them in the 0.1 wording.
#[test]
fn errors_keep_the_cause_as_their_source() {
    use crate::ErrorKind;
    let error = analyze(b"not an object").expect_err("garbage");
    assert_eq!(error.kind(), ErrorKind::Parse);
    assert_eq!(error.to_string(), "cannot parse");
    let source = std::error::Error::source(&error).expect("the parser's error");
    assert_eq!(error.report(), format!("cannot parse: {source}"));

    let path = std::path::Path::new("no/such/app");
    let error = super::analyze_file(path, &super::ReadOptions::default()).expect_err("missing");
    assert_eq!(error.kind(), ErrorKind::Io);
    assert_eq!(error.path(), Some(path));
    assert_eq!(error.to_string(), format!("cannot read {}", path.display()));
    let io = std::error::Error::source(&error)
        .and_then(|s| s.downcast_ref::<std::io::Error>())
        .expect("an io::Error");
    assert_eq!(io.kind(), std::io::ErrorKind::NotFound);
    assert!(
        error
            .report()
            .starts_with(&format!("cannot read {}: ", path.display()))
    );

    let error = analyze(&elf(64, &[(b"table", 0, 8, false, false)])).expect_err("stripped");
    assert_eq!(error.kind(), ErrorKind::NoFunctionSymbols);
    assert!(std::error::Error::source(&error).is_none());
    assert_eq!(
        error.report(),
        "no function symbols in .text (stripped executable? build with CARGO_PROFILE_RELEASE_STRIP=none)"
    );
}

#[test]
fn a_pdb_given_for_an_executable_that_is_not_pe_is_refused() {
    let dir = std::env::temp_dir().join(format!("mono-watch-pdb-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("dir");
    let binary = dir.join("app");
    std::fs::write(&binary, elf(64, &[(V0_MAIN.as_bytes(), 0, 16, true, true)])).expect("write");
    let mut options = super::ReadOptions::default();
    assert!(super::analyze_file(&binary, &options).is_ok());
    options.pdb = Some(dir.join("app.pdb"));
    let error = super::analyze_file(&binary, &options).expect_err("not PE");
    assert_eq!(error.kind(), crate::ErrorKind::Pdb, "{error:?}");
    assert!(
        error.to_string().contains("is not a Windows executable"),
        "{error}"
    );
    let missing = super::analyze_file(&dir.join("missing"), &super::ReadOptions::default())
        .expect_err("missing");
    assert_eq!(missing.kind(), crate::ErrorKind::Io, "{missing:?}");
    std::fs::remove_dir_all(&dir).expect("clean up");
}

/// AArch64 (and 32-bit Arm) ELF files mark code and data inside a function
/// with mapping symbols: `$x` where code starts, `$d` at a literal pool,
/// also as `$x.<n>`. They are not functions and do not end the function
/// they are in; the same file on x86_64 gives the same sizes.
#[test]
fn elf_mapping_symbols_are_neither_functions_nor_boundaries() {
    let symbols: &[Sym] = &[
        (b"$x", 0, 0, false, true),
        (V0_U8.as_bytes(), 0, 64, true, true),
        (b"$d", 40, 0, false, true),
        (b"$x.1", 48, 0, false, true),
        (V0_U32.as_bytes(), 64, 64, true, true),
        (b"$d.2", 100, 0, false, true),
        (V0_MAIN.as_bytes(), 128, 100, true, true),
    ];
    let expected = [
        (V0_U8.to_owned(), 64),
        (V0_U32.to_owned(), 64),
        (V0_MAIN.to_owned(), 100),
    ];
    for machine in [183, 62] {
        let data = elf_for(machine, 256, symbols);
        assert_eq!(sizes(&data), expected, "e_machine {machine}");
        let analysis = analyze(&data).expect("analyze");
        let generic = analysis
            .groups
            .iter()
            .find(|g| g.key == "m::gfn")
            .expect("gfn");
        assert_eq!(
            (generic.copies, generic.bytes),
            (2, 128),
            "e_machine {machine}"
        );
        assert_eq!(analysis.counted_bytes, 228);
    }
    // A name that only starts with `$` is not a mapping symbol.
    let symbols: &[Sym] = &[
        (V0_MAIN.as_bytes(), 0, 64, true, true),
        (b"$xyz", 32, 0, false, true),
    ];
    assert_eq!(
        sizes(&elf_for(183, 64, symbols)),
        [(V0_MAIN.to_owned(), 32)]
    );
}

#[test]
fn automatic_pdb_search_ignores_remote_and_device_prefixes() {
    let binary = std::path::Path::new("out/app.exe");
    for name in [
        r"\\example.invalid\share\app.pdb",
        "//example.invalid/share/app.pdb",
        r"\\?\C:\app.pdb",
        r"\\.\pipe\app.pdb",
        r"\??\UNC\example.invalid\share\app.pdb",
        r"\??\C:\app.pdb",
    ] {
        assert_eq!(
            super::pdb_candidates(name, binary),
            [binary.with_extension("pdb")],
            "{name:?}"
        );
    }
}

#[test]
fn function_prefixes_that_resemble_macho_labels_are_counted() {
    let symbols: &[Sym] = &[
        (b"l_user", 0, 16, true, true),
        (b"L_user", 16, 16, true, true),
    ];
    let expected = [("l_user".to_owned(), 16), ("L_user".to_owned(), 16)];
    for data in [elf(32, symbols), macho(32, symbols)] {
        assert_eq!(sizes(&data), expected);
    }
}
