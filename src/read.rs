//! Reads the text section and the function symbols of an executable.

use std::borrow::Cow;
use std::path::{Path, PathBuf};

use object::{BinaryFormat, Object, ObjectSection, ObjectSymbol, SymbolKind};

use crate::analysis::{Analysis, Function, SizeSource, TextSection, group_functions};
use crate::error::{Error, ErrorKind};

mod compiler;
pub use compiler::DetectedRustc;

/// How [`analyze_file`] finds what it reads besides the executable.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
#[non_exhaustive]
pub struct ReadOptions {
    /// The PDB of a Windows executable. Without it the PDB is looked for
    /// where the executable names it and beside the executable.
    pub pdb: Option<PathBuf>,
}

/// Reads an ELF or Mach-O executable or object file and groups its
/// functions.
///
/// # Errors
/// When the file cannot be parsed, is not ELF or Mach-O, has no text
/// section, or has no function symbols (for example after `strip`).
pub fn analyze(data: &[u8]) -> Result<Analysis, Error> {
    Ok(group_functions(text_section(data)?, data.len() as u64))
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
    let section = pe::text_section(image, pdb)?.ok_or_else(pdb_mismatch)?;
    Ok(group_functions(section, image.len() as u64))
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
    let data = std::fs::read(binary).map_err(|error| Error::io("read", binary, error))?;
    analyze_file_data(&data, binary, options)
}

/// Analyzes an executable and separately reports a Rust compiler version
/// if the readable metadata contains one version in agreement.
/// This partial observation can describe an upstream object or library.
/// Unavailable, unsupported or conflicting metadata yields `None`.
///
/// # Errors
/// As [`analyze_file`].
pub fn analyze_file_with_compiler(
    binary: &Path,
    options: &ReadOptions,
) -> Result<(Analysis, Option<DetectedRustc>), Error> {
    let data = std::fs::read(binary).map_err(|error| Error::io("read", binary, error))?;
    let analysis = analyze_file_data(&data, binary, options)?;
    Ok((analysis, compiler::detect(&data, binary)))
}

fn analyze_file_data(data: &[u8], binary: &Path, options: &ReadOptions) -> Result<Analysis, Error> {
    let Some(named) = pe::pdb_path(data)? else {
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
        return analyze(data);
    };
    match &options.pdb {
        Some(path) => read_explicit_pdb(data, path),
        None => read_discovered_pdb(data, binary, &named),
    }
}

fn pdb_mismatch() -> Error {
    Error::new(
        ErrorKind::Pdb,
        "the PDB is not the one this executable was linked with",
    )
}

fn read_explicit_pdb(data: &[u8], path: &Path) -> Result<Analysis, Error> {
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
    analyze_pe_source(data, pe::PdbSource::owned(pdb)).map_err(|error| error.with_path(path))
}

fn read_discovered_pdb(data: &[u8], binary: &Path, named: &str) -> Result<Analysis, Error> {
    let mut failure = None;
    for path in pdb_candidates(named, binary) {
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
        let error = match pe::text_section(data, pe::PdbSource::owned(pdb)) {
            Ok(Some(section)) => return Ok(group_functions(section, data.len() as u64)),
            Ok(None) => pdb_mismatch(),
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

fn parse_object(data: &[u8]) -> Result<object::File<'_>, Error> {
    object::File::parse(data)
        .map_err(|error| Error::new(ErrorKind::Parse, "cannot parse").with_source(error))
}

fn section_end(name: &str, start: u64, size: u64) -> Result<u64, Error> {
    start.checked_add(size).ok_or_else(|| {
        Error::new(
            ErrorKind::Parse,
            format!("{name} section runs past the end of the address space"),
        )
    })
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
    let file = parse_object(data)?;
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
    let end = section_end(wanted, start, size)?;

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
