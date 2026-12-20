//! Windows (MSVC) executables: the `.text` section comes from the PE image,
//! the function names and lengths from the PDB the linker wrote beside it.

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::collections::btree_map::Entry;

use object::{BinaryFormat, Object, ObjectSection};
use pdb2::FallibleIterator;

use super::{
    SizeSource, Symbol, TO_NEXT_SYMBOL, TextSection, counted_functions, parse_object, section_end,
};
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

type Pdb<'a> = pdb2::PDB<'a, PdbSource<'a>>;
type Symbols = BTreeMap<u64, PdbSymbol>;

struct PeText {
    image_base: u64,
    rvas: std::ops::Range<u64>,
    size: u64,
}

/// Lists the counted functions of the `.text` section. Each PDB procedure
/// gives a name and a length, cut at the next symbol and the section end.
/// Public symbols fill the addresses without a procedure and run to the next
/// symbol. A monomorphized copy is internal to its object file and has no
/// public symbol, so the executable must be built with debug information
/// (`-C debuginfo=line-tables-only` or more) for the PDB to name it.
/// Returns `Ok(None)` when the PDB belongs to another linked build.
pub(super) fn text_section(
    image: &[u8],
    pdb: PdbSource<'_>,
) -> Result<Option<TextSection<'static>>, Error> {
    let file = parse_object(image)?;
    if file.format() != BinaryFormat::Pe {
        return Err(Error::new(
            ErrorKind::Parse,
            format!("not a PE executable: {:?}", file.format()),
        ));
    }
    let codeview = codeview(&file)?;
    let text = pe_text(&file)?;
    let mut pdb = pdb2::PDB::open(pdb).map_err(pdb_error)?;
    let Some(debug) = matching_debug_information(&mut pdb, &codeview)? else {
        return Ok(None);
    };
    let addresses = pdb.address_map().map_err(pdb_error)?;

    let absolute_end = text.image_base.checked_add(text.rvas.end).ok_or_else(|| {
        Error::new(
            ErrorKind::Parse,
            "PE text address runs past the end of the address space",
        )
    })?;
    let mut symbols = read_procedures(&mut pdb, &debug, &addresses, &text.rvas)?;
    read_publics(&mut pdb, &addresses, &text.rvas, &mut symbols)?;
    finish_text(symbols, text.image_base, text.size, absolute_end).map(Some)
}

fn pe_text(file: &object::File<'_>) -> Result<PeText, Error> {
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
    let end = section_end(TEXT, start, size)?;
    Ok(PeText {
        image_base: base,
        rvas: start..end,
        size,
    })
}

fn matching_debug_information<'a>(
    pdb: &mut Pdb<'a>,
    codeview: &object::CodeView<'_>,
) -> Result<Option<pdb2::DebugInformation<'a>>, Error> {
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
    Ok(Some(debug))
}

fn read_procedures(
    pdb: &mut Pdb<'_>,
    debug: &pdb2::DebugInformation<'_>,
    addresses: &pdb2::AddressMap<'_>,
    rvas: &std::ops::Range<u64>,
) -> Result<Symbols, Error> {
    let mut found = BTreeMap::new();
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
                && let Some(rva) = procedure.offset.to_rva(addresses)
                && rvas.contains(&u64::from(rva.0))
            {
                own_procedures += usize::from(own);
                all_procedures += 1;
                keep_symbol(
                    found.entry(u64::from(rva.0)),
                    PdbSymbolKind::Procedure(procedure.len),
                    procedure.name,
                );
            }
        }
    }
    if let Some(reason) = missing_debug_information(own_objects, own_procedures, all_procedures) {
        return Err(Error::new(ErrorKind::Pdb, reason));
    }
    Ok(found)
}

fn read_publics(
    pdb: &mut Pdb<'_>,
    addresses: &pdb2::AddressMap<'_>,
    rvas: &std::ops::Range<u64>,
    found: &mut Symbols,
) -> Result<(), Error> {
    let globals = pdb.global_symbols().map_err(pdb_error)?;
    let mut iter = globals.iter();
    while let Some(symbol) = iter.next().map_err(pdb_error)? {
        if PUBLIC_KINDS.contains(&symbol.raw_kind())
            && let Ok(pdb2::SymbolData::Public(public)) = symbol.parse()
            && let Some(rva) = public.offset.to_rva(addresses)
            && rvas.contains(&u64::from(rva.0))
        {
            keep_symbol(
                found.entry(u64::from(rva.0)),
                PdbSymbolKind::Public {
                    is_function: public.function || public.code,
                },
                public.name,
            );
        }
    }
    Ok(())
}

fn finish_text(
    found: Symbols,
    image_base: u64,
    size: u64,
    absolute_end: u64,
) -> Result<TextSection<'static>, Error> {
    let symbols = found
        .into_iter()
        .map(|(rva, PdbSymbol { name, kind })| {
            let name = if matches!(kind, PdbSymbolKind::Procedure(_)) && name.contains('<') {
                turbofish(&name)
            } else {
                name
            };
            Symbol {
                address: image_base + rva,
                length: kind.length(),
                name: Cow::Owned(name),
                is_function: kind.is_function(),
            }
        })
        .collect();
    counted_functions(symbols, TEXT, SizeSource::PdbLength, size, absolute_end)
}

#[derive(Clone, Copy)]
enum PdbSymbolKind {
    Procedure(u32),
    Public { is_function: bool },
}

impl PdbSymbolKind {
    fn priority(self) -> (bool, bool) {
        (matches!(self, Self::Public { .. }), !self.is_function())
    }

    fn length(self) -> u64 {
        match self {
            Self::Procedure(length) => u64::from(length),
            Self::Public { .. } => TO_NEXT_SYMBOL,
        }
    }

    fn is_function(self) -> bool {
        match self {
            Self::Procedure(_) => true,
            Self::Public { is_function } => is_function,
        }
    }
}

struct PdbSymbol {
    name: String,
    kind: PdbSymbolKind,
}

/// A procedure wins over a public entry at the same address. Among
/// otherwise equivalent candidates prefer the smallest CodeView name.
fn keep_symbol(entry: Entry<'_, u64, PdbSymbol>, kind: PdbSymbolKind, name: pdb2::RawString<'_>) {
    match entry {
        Entry::Vacant(slot) => {
            slot.insert(PdbSymbol {
                name: name.to_string().into_owned(),
                kind,
            });
        }
        Entry::Occupied(mut slot) => {
            let old = slot.get();
            let priority = kind.priority();
            let old_priority = old.kind.priority();
            if priority > old_priority {
                return;
            }
            let name = name.to_string();
            if priority < old_priority || name.as_ref() < old.name.as_str() {
                slot.insert(PdbSymbol {
                    name: name.into_owned(),
                    kind,
                });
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
mod tests;
