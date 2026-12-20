//! Reads the text section and the function symbols of an executable.

use std::borrow::Cow;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

use object::{BinaryFormat, Object, ObjectSection, ObjectSymbol, SymbolKind};

use crate::error::{Error, ErrorKind};
use crate::group::{Keys, crate_of};

/// What one executable contains, grouped by function.
#[derive(Clone, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub struct Analysis {
    /// `__text` on Mach-O, `.text` on ELF and PE.
    pub section: String,
    /// How the function sizes were measured; `None` for an analysis read
    /// back from a record, which does not keep it.
    pub size_source: Option<SizeSource>,
    pub text_bytes: u64,
    pub file_bytes: u64,
    /// Sum of the sizes of the counted functions; never above `text_bytes`.
    pub counted_bytes: u64,
    /// Sorted by bytes (descending), then key.
    pub groups: Vec<Group>,
}

impl Analysis {
    /// Bytes of the text section that no counted function owns: padding,
    /// labels that are not functions, and anything else.
    #[must_use]
    pub fn unattributed_bytes(&self) -> u64 {
        self.text_bytes.saturating_sub(self.counted_bytes)
    }
}

/// All copies of one function after type arguments are removed.
#[derive(Clone, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub struct Group {
    /// The function name without type arguments and without the hash.
    pub key: String,
    /// The crate the function belongs to; `core`, `alloc` and `std` are all
    /// `std`.
    pub crate_name: String,
    pub copies: u64,
    pub bytes: u64,
}

/// Where the size of each function comes from. Every size is cut at the
/// next symbol and the section end.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub enum SizeSource {
    /// The ELF symbol size (`st_size`).
    SymbolSize,
    /// The distance to the next symbol (Mach-O has no sizes; approximate).
    NextSymbol,
    /// The procedure length in the PDB of a Windows executable.
    PdbLength,
}

impl SizeSource {
    /// A stable lowercase name: `symbol-size`, `next-symbol` or
    /// `pdb-length`.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::SymbolSize => "symbol-size",
            Self::NextSymbol => "next-symbol",
            Self::PdbLength => "pdb-length",
        }
    }
}

/// How [`analyze_file`] finds what it reads besides the executable.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
#[non_exhaustive]
pub struct ReadOptions {
    /// The PDB of a Windows executable. Without it the PDB is looked for
    /// where the executable names it and beside the executable.
    pub pdb: Option<PathBuf>,
}

/// The text section of one file and the functions counted in it. Names
/// are borrowed from the file data where they can be.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct TextSection<'a> {
    /// `__text` on Mach-O, `.text` on ELF and PE.
    pub name: String,
    pub bytes: u64,
    pub size_source: SizeSource,
    /// Sorted by address.
    pub functions: Vec<Function<'a>>,
}

/// One function symbol with the size this tool assigns to it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct Function<'a> {
    /// Borrowed from the file, or owned when it had to be changed (bytes
    /// that are not UTF-8) or came from a PDB.
    pub name: Cow<'a, str>,
    pub address: u64,
    pub size: u64,
}

/// Reads an ELF or Mach-O executable or object file and groups its
/// functions.
///
/// # Errors
/// When the file cannot be parsed, is not ELF or Mach-O, has no text
/// section, or has no function symbols (for example after `strip`).
pub fn analyze(data: &[u8]) -> Result<Analysis, Error> {
    Ok(group(text_section(data)?, data.len() as u64))
}

/// Reads a Windows (MSVC) executable, whose function symbols are in the PDB
/// that the linker wrote beside it, and groups its functions.
///
/// # Errors
/// As [`analyze`], and also when the PDB is not the one the executable was
/// linked with or lacks the debug information that names the copies.
pub fn analyze_pe(image: &[u8], pdb: &[u8]) -> Result<Analysis, Error> {
    analyze_pe_source(image, pe::PdbSource::Borrowed(pdb))
}

fn analyze_pe_source(image: &[u8], pdb: pe::PdbSource<'_>) -> Result<Analysis, Error> {
    let section = pe::text_section(image, pdb)?.ok_or_else(|| {
        Error::new(
            ErrorKind::Pdb,
            "the PDB is not the one this executable was linked with",
        )
    })?;
    Ok(group(section, image.len() as u64))
}

/// Reads the executable at `binary` and groups its functions. ELF and Mach-O
/// carry their function symbols; a Windows executable names the PDB that
/// does. Unless `options.pdb` gives it, that path is tried first, then the
/// PDB beside the executable with the same stem, also with `-` as `_` (the
/// build directory moved). Embedded network and device paths are ignored.
/// The first readable PDB matching the executable's link identity is used.
///
/// # Errors
/// As [`analyze_pe`], and when a file cannot be read, the PDB is missing, or
/// a PDB is given for an executable that is not a PE file.
pub fn analyze_file(binary: &Path, options: &ReadOptions) -> Result<Analysis, Error> {
    let read = |path: &Path| std::fs::read(path).map_err(|e| Error::io("read", path, e));
    let data = read(binary)?;
    let Some(named) = pe::pdb_path(&data)? else {
        if let Some(pdb) = &options.pdb {
            return Err(Error::new(
                ErrorKind::Pdb,
                format!(
                    "a PDB ({}) was given, but {} is not a Windows executable",
                    pdb.display(),
                    binary.display()
                ),
            ));
        }
        return analyze(&data);
    };
    if let Some(path) = &options.pdb {
        let pdb = std::fs::read(path).map_err(|error| {
            if error.kind() == std::io::ErrorKind::NotFound {
                Error::new(
                    ErrorKind::Pdb,
                    format!("cannot find the PDB {}", path.display()),
                )
            } else {
                Error::io("read", path, error)
            }
        })?;
        return analyze_pe_source(&data, pe::PdbSource::owned(pdb))
            .map_err(|error| error.with_path(path));
    }
    let mut failure = None;
    for path in pdb_candidates(&named, binary) {
        let candidate = std::fs::metadata(&path).and_then(|metadata| {
            if metadata.is_file() {
                std::fs::read(&path).map(Some)
            } else {
                Ok(None)
            }
        });
        let pdb = match candidate {
            Ok(Some(pdb)) => pdb,
            Ok(None) => continue,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(error) => {
                failure.get_or_insert_with(|| Error::io("read", &path, error));
                continue;
            }
        };
        let error = match pe::text_section(&data, pe::PdbSource::owned(pdb)) {
            Ok(Some(section)) => return Ok(group(section, data.len() as u64)),
            Ok(None) => Error::new(
                ErrorKind::Pdb,
                "the PDB is not the one this executable was linked with",
            ),
            Err(error) => error,
        };
        failure.get_or_insert_with(|| error.with_path(&path));
    }
    Err(failure
        .unwrap_or_else(|| Error::new(ErrorKind::Pdb, format!("cannot find the PDB {named}"))))
}

/// Where the PDB of `binary` may be: the path the executable names, the PDB
/// beside it with the same stem, and that stem with `-` as `_` (Cargo writes
/// `my-app.exe` beside `my_app.pdb`).
fn pdb_candidates(named: &str, binary: &Path) -> Vec<PathBuf> {
    let beside = binary.with_extension("pdb");
    let mut paths = Vec::with_capacity(3);
    // The executable supplies this string. Windows treats slash and
    // backslash alike in network and device prefixes.
    if !matches!(
        named.as_bytes(),
        [b'/' | b'\\', b'/' | b'\\', ..] | [b'/' | b'\\', b'?', b'?', b'/' | b'\\', ..]
    ) {
        paths.push(PathBuf::from(named));
    }
    paths.push(beside.clone());
    if let Some(stem) = binary.file_stem().and_then(|stem| stem.to_str())
        && stem.contains('-')
    {
        paths.push(beside.with_file_name(format!("{}.pdb", stem.replace('-', "_"))));
    }
    paths
}

/// The PDB path a PE executable names, or `None` for any other file.
#[cfg(test)]
pub(crate) fn pe_pdb_path(data: &[u8]) -> Result<Option<String>, Error> {
    pe::pdb_path(data)
}

fn group(text: TextSection<'_>, file_bytes: u64) -> Analysis {
    let TextSection {
        name: section,
        bytes: text_bytes,
        size_source,
        functions,
    } = text;
    // The order comes from the sort below (size, then key), so a hash map
    // is enough here; a key is allocated only the first time it is seen.
    let mut groups: HashMap<String, (u64, u64)> = HashMap::with_capacity(functions.len());
    let mut counted_bytes = 0;
    let mut keys = Keys::default();
    for function in &functions {
        let key = keys.key(&function.name);
        let entry = match groups.get_mut(key) {
            Some(entry) => entry,
            None => groups.entry(key.to_owned()).or_default(),
        };
        entry.0 += 1;
        entry.1 += function.size;
        counted_bytes += function.size;
    }
    let mut groups: Vec<Group> = groups
        .into_iter()
        .map(|(key, (copies, bytes))| Group {
            crate_name: crate_of(&key),
            key,
            copies,
            bytes,
        })
        .collect();
    groups.sort_by(|a, b| b.bytes.cmp(&a.bytes).then_with(|| a.key.cmp(&b.key)));
    Analysis {
        section,
        size_source: Some(size_source),
        text_bytes,
        file_bytes,
        counted_bytes: counted_bytes.min(text_bytes),
        groups,
    }
}

/// A name and a possible function boundary in a text section.
struct Symbol<'a> {
    address: u64,
    length: u64,
    name: Cow<'a, str>,
    is_function: bool,
}

const TO_NEXT_SYMBOL: u64 = u64::MAX;

/// Lists the counted functions of the text section.
///
/// ELF uses each `STT_FUNC` size (PE, read by [`analyze_pe`], the PDB procedure length), cut at the next symbol and the section end;
/// ELF mapping symbols (`$x`, `$d`) are skipped. Mach-O has no sizes, so a function runs to
/// the next symbol of the same section; symbols that are not functions
/// (`ltmp*`, `Ltmp*`, `GCC_except_table*`, `l_*`, `L_*`) still end the previous one but
/// are not counted. Aliases at one address are counted once.
///
/// # Errors
/// See [`analyze`].
pub(crate) fn text_section(data: &[u8]) -> Result<TextSection<'_>, Error> {
    let file = object::File::parse(data)
        .map_err(|error| Error::new(ErrorKind::Parse, "cannot parse").with_source(error))?;
    let format = file.format();
    let (wanted, size_source) = match format {
        BinaryFormat::MachO => ("__text", SizeSource::NextSymbol),
        BinaryFormat::Elf => (".text", SizeSource::SymbolSize),
        other => {
            return Err(Error::new(
                ErrorKind::UnsupportedFormat,
                format!("unsupported format {other:?}"),
            ));
        }
    };
    let section = file
        .sections()
        .find(|s| {
            s.name() == Ok(wanted)
                && (format != BinaryFormat::MachO || s.segment_name() == Ok(Some("__TEXT")))
        })
        .ok_or_else(|| Error::new(ErrorKind::NoTextSection, format!("no {wanted} section")))?;
    let (index, start, size) = (section.index(), section.address(), section.size());
    let end = start.checked_add(size).ok_or_else(|| {
        Error::new(
            ErrorKind::Parse,
            format!("{wanted} section runs past the end of the address space"),
        )
    })?;

    let mut symbols = Vec::new();
    for symbol in file.symbols() {
        if symbol.section_index() != Some(index) {
            continue;
        }
        // A name that is not UTF-8 still marks where a function starts.
        let Ok(bytes) = symbol.name_bytes() else {
            continue;
        };
        if format == BinaryFormat::Elf && is_mapping_symbol(bytes) {
            continue;
        }
        let address = symbol.address();
        if address < start || address >= end {
            continue;
        }
        // Names are borrowed from the file; only one that is not UTF-8 is
        // copied, with the bad bytes replaced. `from_utf8` checks the common
        // case faster than `from_utf8_lossy`.
        let name = match std::str::from_utf8(bytes) {
            Ok(name) => Cow::Borrowed(name),
            Err(_) => String::from_utf8_lossy(bytes),
        };
        let function = symbol.kind() == SymbolKind::Text
            && !(format == BinaryFormat::MachO && is_label(&name));
        let name = match (format, name) {
            (BinaryFormat::MachO, Cow::Borrowed(name)) => {
                Cow::Borrowed(name.strip_prefix('_').unwrap_or(name))
            }
            (BinaryFormat::MachO, Cow::Owned(name)) => {
                Cow::Owned(name.strip_prefix('_').unwrap_or(&name).to_owned())
            }
            (_, name) => name,
        };
        symbols.push(Symbol {
            address,
            length: symbol.size(),
            name,
            is_function: function,
        });
    }
    if format == BinaryFormat::MachO {
        // Mach-O has no sizes: each function runs to the next symbol.
        for symbol in &mut symbols {
            symbol.length = TO_NEXT_SYMBOL;
        }
    }
    counted_functions(symbols, wanted, size_source, size, end)
}

/// Turns the symbols of one section into the counted functions. Aliases at one address count once, and no
/// function reaches past the next symbol or the section `end`.
fn counted_functions<'a>(
    mut symbols: Vec<Symbol<'a>>,
    section: &str,
    size_source: SizeSource,
    section_bytes: u64,
    end: u64,
) -> Result<TextSection<'a>, Error> {
    // Functions first at one address so an alias label does not hide them.
    symbols.sort_by(|a, b| {
        a.address
            .cmp(&b.address)
            .then_with(|| b.is_function.cmp(&a.is_function))
            .then_with(|| a.name.cmp(&b.name))
    });
    symbols.dedup_by_key(|symbol| symbol.address);

    let mut functions = Vec::new();
    for i in 0..symbols.len() {
        let symbol = &symbols[i];
        if !symbol.is_function {
            continue;
        }
        // Nothing may reach past the next symbol or the section end, so the
        // counted bytes never exceed the section even for broken sizes.
        let address = symbol.address;
        let room = symbols.get(i + 1).map_or(end, |next| next.address) - address;
        let size = symbol.length.min(room);
        if size == 0 {
            continue;
        }
        // Each name is moved out once, still borrowed from the file.
        functions.push(Function {
            name: std::mem::take(&mut symbols[i].name),
            address,
            size,
        });
    }
    if functions.is_empty() {
        return Err(Error::new(
            ErrorKind::NoFunctionSymbols,
            format!(
                "no function symbols in {section} (stripped executable? build with CARGO_PROFILE_RELEASE_STRIP=none)"
            ),
        ));
    }
    Ok(TextSection {
        name: section.to_owned(),
        bytes: section_bytes,
        size_source,
        functions,
    })
}

/// An ELF mapping symbol of Arm and AArch64 (`$a`, `$t`, `$d`, `$x`, also
/// with `.<anything>` after it): it marks where code or data starts inside
/// a function, so it is neither a function nor where one ends.
pub(crate) fn is_mapping_symbol(name: &[u8]) -> bool {
    matches!(
        name,
        [b'$', b'a' | b't' | b'd' | b'x'] | [b'$', b'a' | b't' | b'd' | b'x', b'.', ..]
    )
}

fn is_label(name: &str) -> bool {
    name.starts_with("ltmp")
        || name.starts_with("GCC_except_table")
        || name.starts_with("l_")
        || name.starts_with("Ltmp")
        || name.starts_with("L_")
}

mod pe;

#[cfg(test)]
mod fixture;
#[cfg(test)]
mod tests;
