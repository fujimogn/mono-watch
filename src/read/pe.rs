//! Windows (MSVC) executables: the `.text` section comes from the PE image,
//! the function names and lengths from the PDB the linker wrote beside it.

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::collections::btree_map::Entry;

use object::{BinaryFormat, Object, ObjectSection};
use pdb2::FallibleIterator;

use super::{SizeSource, TextSection, counted_functions};
use crate::error::{Error, ErrorKind};

const TEXT: &str = ".text";

pub(super) fn pdb_path(data: &[u8]) -> Result<Option<String>, Error> {
    let Ok(file) = object::File::parse(data) else {
        return Ok(None);
    };
    if file.format() != BinaryFormat::Pe {
        return Ok(None);
    }
    let codeview = codeview(&file)?;
    Ok(Some(String::from_utf8_lossy(codeview.path()).into_owned()))
}

fn codeview<'a>(file: &'a object::File<'a>) -> Result<object::CodeView<'a>, Error> {
    file.pdb_info()
        .map_err(|error| {
            Error::new(ErrorKind::Pdb, "cannot read the CodeView record").with_source(error)
        })?
        .ok_or_else(|| {
            Error::new(
                ErrorKind::Pdb,
                "no PDB named in the executable (built without debug info?)",
            )
        })
}

/// The CodeView record kinds (cvinfo.h) that `pdb2` 0.11 parses as
/// `SymbolData::Procedure`: `S_LPROC32`, `S_GPROC32`, their `_ST`, `_ID` and
/// `_DPC` forms, as the `match` in its `TryFromCtx for SymbolData` lists
/// them. `pdb2` does not export its constants; a test on Windows checks
/// every record of a real PDB against this table, so a kind added by a
/// later `pdb2` is caught instead of silently skipped.
const PROCEDURE_KINDS: [u16; 8] = [
    0x110f, 0x1110, 0x100a, 0x100b, 0x1146, 0x1147, 0x1155, 0x1156,
];
/// `S_PUB32` and `S_PUB32_ST`, which `pdb2` 0.11 parses as
/// `SymbolData::Public`.
const PUBLIC_KINDS: [u16; 2] = [0x110e, 0x1009];

// The file reader already owns the PDB bytes. A SourceView must be
// 'static, so a view keeps the input alive without copying its pages.
// The borrowed public API still uses the default source for its views.
#[derive(Clone)]
pub(super) enum PdbSource<'a> {
    Borrowed(&'a [u8]),
    Owned(std::sync::Arc<Vec<u8>>),
}

impl PdbSource<'_> {
    pub(super) fn owned(bytes: Vec<u8>) -> Self {
        Self::Owned(std::sync::Arc::new(bytes))
    }
}

impl AsRef<[u8]> for PdbSource<'_> {
    fn as_ref(&self) -> &[u8] {
        match self {
            Self::Borrowed(bytes) => bytes,
            Self::Owned(bytes) => bytes.as_slice(),
        }
    }
}

impl std::fmt::Debug for PdbSource<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("PdbSource")
            .field(&self.as_ref().len())
            .finish()
    }
}

impl<'a> pdb2::Source<'a> for PdbSource<'a> {
    fn view(
        &mut self,
        slices: &[pdb2::SourceSlice],
    ) -> std::io::Result<Box<dyn pdb2::SourceView<'a> + Send + Sync>> {
        if let (Self::Owned(bytes), [slice]) = (&*self, slices)
            && let Ok(start) = usize::try_from(slice.offset)
            && let Some(end) = start.checked_add(slice.size)
            && end <= bytes.len()
        {
            return Ok(Box::new(PdbSpan {
                bytes: bytes.clone(),
                range: start..end,
            }));
        }
        // Fragmented streams and bad ranges retain the default read behavior.
        pdb2::Source::view(&mut std::io::Cursor::new(self.clone()), slices)
    }
}

struct PdbSpan {
    bytes: std::sync::Arc<Vec<u8>>,
    range: std::ops::Range<usize>,
}

impl std::fmt::Debug for PdbSpan {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("PdbSpan").field(&self.range).finish()
    }
}

impl pdb2::SourceView<'_> for PdbSpan {
    fn as_slice(&self) -> &[u8] {
        &self.bytes[self.range.clone()]
    }
}

fn pdb_error(error: pdb2::Error) -> Error {
    Error::new(ErrorKind::Pdb, "cannot read the PDB").with_source(error)
}

fn parse(image: &[u8]) -> Result<object::File<'_>, Error> {
    object::File::parse(image)
        .map_err(|error| Error::new(ErrorKind::Parse, "cannot parse").with_source(error))
}

/// Lists the counted functions of the `.text` section. Each PDB procedure
/// gives a name and a length, cut at the next symbol and the section end.
/// Public symbols fill the addresses without a procedure and run to the next
/// symbol. A monomorphized copy is internal to its object file and has no
/// public symbol, so the executable must be built with debug information
/// (`-C debuginfo=line-tables-only` or more) for the PDB to name it.
pub(super) fn text_section(
    image: &[u8],
    pdb: PdbSource<'_>,
) -> Result<Option<TextSection<'static>>, Error> {
    let file = parse(image)?;
    if file.format() != BinaryFormat::Pe {
        return Err(Error::new(
            ErrorKind::Parse,
            format!("not a PE executable: {:?}", file.format()),
        ));
    }
    let codeview = codeview(&file)?;
    let section = file
        .sections()
        .find(|s| s.name() == Ok(TEXT))
        .ok_or_else(|| Error::new(ErrorKind::NoTextSection, format!("no {TEXT} section")))?;
    let base = file.relative_address_base();
    let start = section.address().checked_sub(base).ok_or_else(|| {
        Error::new(
            ErrorKind::Parse,
            format!("{TEXT} section starts below the image base"),
        )
    })?;
    let size = section.size();
    let end = start.checked_add(size).ok_or_else(|| {
        Error::new(
            ErrorKind::Parse,
            format!("{TEXT} section runs past the end of the address space"),
        )
    })?;

    let mut pdb = pdb2::PDB::open(pdb).map_err(pdb_error)?;
    let information = pdb.pdb_information().map_err(pdb_error)?;
    let (guid, info_age) = (information.guid.to_bytes_le(), information.age);
    if guid != codeview.guid() {
        return Ok(None);
    }
    let debug = pdb.debug_information().map_err(pdb_error)?;
    // The linker records the original age in DBI. Other tools may advance
    // the Info stream's age without changing the linked symbol addresses.
    if !debug
        .age()
        .map_or(info_age >= codeview.age(), |age| age == codeview.age())
    {
        return Ok(None);
    }
    let addresses = pdb.address_map().map_err(pdb_error)?;

    let absolute_end = base.checked_add(end).ok_or_else(|| {
        Error::new(
            ErrorKind::Parse,
            "PE text address runs past the end of the address space",
        )
    })?;
    let inside = |rva: u64| (start..end).contains(&rva);
    // Address -> (length, name, function), procedures first.
    let mut found: BTreeMap<u64, (u64, String, bool)> = BTreeMap::new();
    let mut modules = debug.modules().map_err(pdb_error)?;
    // The executable's own crate is linked as rustc objects directly, its
    // dependencies from archives. Without debug information those objects
    // have no procedure records, and every copy compiled there would be
    // missed without a word.
    let mut own_objects = 0usize;
    let mut own_procedures = 0usize;
    let mut all_procedures = 0usize;
    while let Some(module) = modules.next().map_err(pdb_error)? {
        let own = module.module_name() == module.object_file_name()
            && module.module_name().ends_with(".rcgu.o");
        own_objects += usize::from(own);
        let Some(info) = pdb.module_info(&module).map_err(pdb_error)? else {
            continue;
        };
        let mut symbols = info.symbols().map_err(pdb_error)?;
        while let Some(symbol) = symbols.next().map_err(pdb_error)? {
            // Most records are inline sites; look at the kind before
            // parsing so only procedures are.
            if PROCEDURE_KINDS.contains(&symbol.raw_kind())
                && let Ok(pdb2::SymbolData::Procedure(procedure)) = symbol.parse()
                && let Some(rva) = procedure.offset.to_rva(&addresses)
                && inside(u64::from(rva.0))
            {
                own_procedures += usize::from(own);
                all_procedures += 1;
                keep_symbol(
                    found.entry(u64::from(rva.0)),
                    u64::from(procedure.len),
                    procedure.name,
                    true,
                );
            }
        }
    }
    if let Some(reason) = missing_debug_information(own_objects, own_procedures, all_procedures) {
        return Err(Error::new(ErrorKind::Pdb, reason));
    }
    let globals = pdb.global_symbols().map_err(pdb_error)?;
    let mut iter = globals.iter();
    while let Some(symbol) = iter.next().map_err(pdb_error)? {
        if PUBLIC_KINDS.contains(&symbol.raw_kind())
            && let Ok(pdb2::SymbolData::Public(public)) = symbol.parse()
            && let Some(rva) = public.offset.to_rva(&addresses)
            && inside(u64::from(rva.0))
        {
            keep_symbol(
                found.entry(u64::from(rva.0)),
                u64::MAX,
                public.name,
                public.function || public.code,
            );
        }
    }
    let symbols = found
        .into_iter()
        .map(|(rva, (length, name, function))| {
            let name = if length != u64::MAX && name.contains('<') {
                turbofish(&name)
            } else {
                name
            };
            (base + rva, length, Cow::Owned(name), function)
        })
        .collect();
    counted_functions(symbols, TEXT, SizeSource::PdbLength, size, absolute_end).map(Some)
}

/// A procedure wins over a public entry at the same address. Among
/// otherwise equivalent candidates prefer the smallest CodeView name.
fn keep_symbol(
    entry: Entry<'_, u64, (u64, String, bool)>,
    length: u64,
    name: pdb2::RawString<'_>,
    function: bool,
) {
    match entry {
        Entry::Vacant(slot) => {
            slot.insert((length, name.to_string().into_owned(), function));
        }
        Entry::Occupied(mut slot) => {
            let (old_length, old_name, old_function) = slot.get();
            let kind = (length == u64::MAX, !function);
            let old_kind = (*old_length == u64::MAX, !old_function);
            if kind > old_kind {
                return;
            }
            let name = name.to_string();
            if kind < old_kind || name.as_ref() < old_name {
                slot.insert((length, name.into_owned(), function));
            }
        }
    }
}

/// The reason to stop when the PDB cannot name the copies: the executable's
/// own objects have no procedure records, or, when no own object is
/// recognized, the PDB has no procedure record at all.
fn missing_debug_information(
    own_objects: usize,
    own_procedures: usize,
    all_procedures: usize,
) -> Option<&'static str> {
    if own_objects > 0 && own_procedures == 0 {
        Some(
            "no procedure records for the executable's own code in the PDB (build with -C debuginfo=line-tables-only or more)",
        )
    } else if own_objects == 0 && all_procedures == 0 {
        Some("no procedure records in the PDB (build with -C debuginfo=line-tables-only or more)")
    } else {
        None
    }
}

/// CodeView names a copy `app::widen<u8>`; the demangled form that
/// `group_key` strips is `app::widen::<u8>`. A `<` right after a name
/// starts type arguments there; one at the start or after `::` or a space
/// opens a qualified path (`<A as B>::f`) and stays.
fn turbofish(name: &str) -> String {
    let mut out = String::with_capacity(name.len() + 8);
    for c in name.chars() {
        if c == '<' && out.ends_with(|p: char| p.is_alphanumeric() || p == '_' || p == '$') {
            out.push_str("::");
        }
        out.push(c);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::{missing_debug_information, turbofish};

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
}

#[cfg(test)]
#[test]
fn pdb_alias_order_does_not_change_the_selected_name() {
    for names in [["z", "a"], ["a", "z"]] {
        let mut symbols = BTreeMap::new();
        keep_symbol(symbols.entry(12), u64::MAX, "A-public".into(), true);
        for name in names {
            keep_symbol(symbols.entry(12), 16, name.into(), true);
        }
        keep_symbol(symbols.entry(12), u64::MAX, "B-public".into(), true);
        assert_eq!(symbols[&12], (16, "a".to_owned(), true));
    }
}

#[cfg(test)]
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
