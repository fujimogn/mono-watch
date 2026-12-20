use std::collections::BTreeMap;

use super::{PdbSource, PdbSymbolKind, keep_symbol, missing_debug_information, turbofish};

/// Every record of a real PDB that `pdb2` parses as a procedure or a
/// public symbol has a kind in the tables, so checking the kind first
/// skips none of them.
#[cfg(windows)]
#[test]
fn the_kind_tables_cover_every_procedure_and_public_record() {
    use pdb2::FallibleIterator as _;
    let dir = std::env::temp_dir().join(format!("mono-watch-kinds-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("dir");
    let source = dir.join("app.rs");
    std::fs::write(
        &source,
        "#[inline(never)] fn w<T: Into<u64>>(x: T) -> u64 { x.into() }\nfn main() { println!(\"{}\", w(1u8) + w(2u32)); }\n",
    )
    .expect("write");
    let rustc = std::env::var("RUSTC").unwrap_or_else(|_| "rustc".to_owned());
    let status = std::process::Command::new(rustc)
        .args([
            "-O",
            "-C",
            "debuginfo=line-tables-only",
            "--crate-name",
            "app",
            "-o",
        ])
        .arg(dir.join("app.exe"))
        .arg(&source)
        .env_remove("RUSTFLAGS")
        .status()
        .expect("rustc");
    assert!(status.success());
    let file = std::fs::File::open(dir.join("app.pdb")).expect("pdb");
    let mut pdb = pdb2::PDB::open(file).expect("open");
    let (mut procedures, mut publics) = (0, 0);
    let mut check = |symbol: pdb2::Symbol<'_>| match symbol.parse() {
        Ok(pdb2::SymbolData::Procedure(_)) => {
            assert!(
                super::PROCEDURE_KINDS.contains(&symbol.raw_kind()),
                "{:#x}",
                symbol.raw_kind()
            );
            procedures += 1;
        }
        Ok(pdb2::SymbolData::Public(_)) => {
            assert!(
                super::PUBLIC_KINDS.contains(&symbol.raw_kind()),
                "{:#x}",
                symbol.raw_kind()
            );
            publics += 1;
        }
        _ => {}
    };
    let globals = pdb.global_symbols().expect("globals");
    let mut iter = globals.iter();
    while let Some(symbol) = iter.next().expect("next") {
        check(symbol);
    }
    let information = pdb.debug_information().expect("dbi");
    let mut modules = information.modules().expect("modules");
    while let Some(module) = modules.next().expect("module") {
        let Some(info) = pdb.module_info(&module).expect("info") else {
            continue;
        };
        let mut symbols = info.symbols().expect("symbols");
        while let Some(symbol) = symbols.next().expect("next") {
            check(symbol);
        }
    }
    assert!(procedures > 0 && publics > 0, "{procedures} {publics}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_pdb_without_procedures_for_the_own_code_is_refused() {
    // (own objects, own procedures, all procedures)
    assert!(missing_debug_information(2, 0, 240).is_some());
    // No own object recognized and no procedure at all: nothing to count.
    assert!(missing_debug_information(0, 0, 0).is_some());
    assert!(missing_debug_information(2, 6, 246).is_none());
    // Own objects not recognized (another linker), but debug information
    // is there: read what the PDB names.
    assert!(missing_debug_information(0, 0, 240).is_none());
}

#[test]
fn codeview_type_arguments_take_the_demangled_form() {
    for (codeview, demangled) in [
        ("app::widen<u8>", "app::widen::<u8>"),
        ("app::f<tuple$<u8,u32> >", "app::f::<tuple$::<u8,u32> >"),
        (
            "<app::A as core::fmt::Debug>::fmt",
            "<app::A as core::fmt::Debug>::fmt",
        ),
        (
            "core::ptr::drop_in_place<ref$<str> >",
            "core::ptr::drop_in_place::<ref$::<str> >",
        ),
        ("memcpy", "memcpy"),
    ] {
        assert_eq!(turbofish(codeview), demangled);
    }
}

#[test]
fn pdb_alias_order_does_not_change_the_selected_name() {
    for names in [["z", "a"], ["a", "z"]] {
        let mut symbols = BTreeMap::new();
        let public = PdbSymbolKind::Public { is_function: true };
        keep_symbol(symbols.entry(12), public, "A-public".into());
        for name in names {
            keep_symbol(symbols.entry(12), PdbSymbolKind::Procedure(16), name.into());
        }
        keep_symbol(symbols.entry(12), public, "B-public".into());
        assert!(matches!(symbols[&12].kind, PdbSymbolKind::Procedure(16)));
        assert_eq!(symbols[&12].name, "a");
    }
}

#[test]
fn pdb_source_borrows_one_contiguous_slice() {
    use pdb2::{Source, SourceSlice};

    let data = b"0123456789";
    let owned = data.to_vec();
    let pointer = owned.as_ptr().wrapping_add(2);
    let mut source = PdbSource::owned(owned);
    let slice = SourceSlice { offset: 2, size: 5 };
    let view = source.view(&[slice]).unwrap();
    assert_eq!(view.as_slice().as_ptr(), pointer);
    drop(source);
    assert_eq!(view.as_slice(), &data[2..7]);
    let mut source = PdbSource::owned(data.to_vec());

    for slices in [
        vec![slice, SourceSlice { offset: 0, size: 1 }, slice],
        vec![SourceSlice { offset: 9, size: 2 }],
        vec![SourceSlice {
            offset: 20,
            size: 0,
        }],
        vec![],
    ] {
        let expected = std::io::Cursor::new(data).view(&slices);
        let actual = source.view(&slices);
        match (expected, actual) {
            (Ok(expected), Ok(actual)) => assert_eq!(actual.as_slice(), expected.as_slice()),
            (Err(expected), Err(actual)) => {
                assert_eq!(actual.kind(), expected.kind());
                assert_eq!(actual.to_string(), expected.to_string());
            }
            (expected, actual) => panic!("{expected:?} != {actual:?}"),
        }
    }
}
