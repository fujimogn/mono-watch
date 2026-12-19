//! Reads the text section and the function symbols of an executable.

use std::borrow::Cow;
use std::collections::HashMap;

use object::{BinaryFormat, Object, ObjectSection, ObjectSymbol, SymbolKind};

use crate::group::{Keys, crate_of};

/// What one executable contains, grouped by function.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Analysis {
    /// `__text` on Mach-O, `.text` on ELF and PE.
    pub section: String,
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
pub struct Group {
    pub key: String,
    pub krate: String,
    pub copies: u64,
    pub bytes: u64,
}

/// The text section of one file and the functions counted in it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TextSection {
    /// `__text` on Mach-O, `.text` on ELF and PE.
    pub name: String,
    pub bytes: u64,
    /// Sorted by address.
    pub functions: Vec<Function>,
}

/// One function symbol with the size this tool assigns to it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Function {
    pub name: String,
    pub address: u64,
    pub size: u64,
}

/// Reads an executable or object file and groups its functions.
///
/// # Errors
/// Returns a one-line reason when the file cannot be parsed, has no text
/// section, or has no function symbols (for example after `strip`).
pub fn analyze(data: &[u8]) -> Result<Analysis, String> {
    Ok(group(text_section(data)?, data.len() as u64))
}

/// Reads a Windows (MSVC) executable, whose function symbols are in the PDB
/// that the linker wrote beside it, and groups its functions.
///
/// # Errors
/// As [`analyze`], and also when the PDB is not the one the executable was
/// linked with.
pub fn analyze_pe(image: &[u8], pdb: &[u8]) -> Result<Analysis, String> {
    Ok(group(pe::text_section(image, pdb)?, image.len() as u64))
}

/// Reads the executable at `binary` and groups its functions. ELF and Mach-O
/// carry their function symbols; a Windows executable names the PDB that
/// does. That path is tried first, then the PDB beside the executable with
/// the same stem, also with `-` as `_` (the build directory moved); the
/// first whose GUID matches the executable is used.
///
/// # Errors
/// As [`analyze_pe`], and when a file cannot be read or the PDB is missing.
pub fn analyze_file(binary: &std::path::Path) -> Result<Analysis, String> {
    let read = |path: &std::path::Path| {
        std::fs::read(path).map_err(|e| format!("cannot read {}: {e}", path.display()))
    };
    let data = read(binary)?;
    let Some(named) = pe_pdb_path(&data)? else {
        return analyze(&data);
    };
    // The named path first, then the ones beside the executable; the first
    // whose GUID matches is the one the executable was linked with.
    let mut stale = None;
    for path in pdb_candidates(&named, binary) {
        if !path.is_file() {
            continue;
        }
        let pdb = read(&path)?;
        if pe::pdb_matches(&data, &pdb)? {
            return analyze_pe(&data, &pdb);
        }
        stale.get_or_insert(path);
    }
    Err(match stale {
        Some(path) => format!(
            "the PDB {} is not the one this executable was linked with",
            path.display()
        ),
        None => format!("cannot find the PDB {named}"),
    })
}

/// Where the PDB of `binary` may be: the path the executable names, the PDB
/// beside it with the same stem, and that stem with `-` as `_` (Cargo writes
/// `my-app.exe` beside `my_app.pdb`).
fn pdb_candidates(named: &str, binary: &std::path::Path) -> Vec<std::path::PathBuf> {
    let beside = binary.with_extension("pdb");
    let mut paths = vec![std::path::PathBuf::from(named), beside.clone()];
    if let Some(stem) = binary.file_stem().and_then(|stem| stem.to_str())
        && stem.contains('-')
    {
        paths.push(beside.with_file_name(format!("{}.pdb", stem.replace('-', "_"))));
    }
    paths
}

/// The PDB path that a PE executable names in its CodeView record, or `None`
/// when `data` is not a PE executable.
///
/// # Errors
/// Returns a one-line reason when `data` is a PE executable without a
/// readable CodeView record (built without debug information).
pub fn pe_pdb_path(data: &[u8]) -> Result<Option<String>, String> {
    pe::pdb_path(data)
}

fn group(text: TextSection, file_bytes: u64) -> Analysis {
    let TextSection {
        name: section,
        bytes: text_bytes,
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
            krate: crate_of(&key),
            key,
            copies,
            bytes,
        })
        .collect();
    groups.sort_by(|a, b| b.bytes.cmp(&a.bytes).then_with(|| a.key.cmp(&b.key)));
    Analysis {
        section,
        text_bytes,
        file_bytes,
        counted_bytes: counted_bytes.min(text_bytes),
        groups,
    }
}

/// Lists the counted functions of the text section.
///
/// ELF uses each `STT_FUNC` size (PE, read by [`analyze_pe`], the PDB procedure length), cut at the next symbol and the section end. Mach-O has no sizes, so a function runs to
/// the next symbol of the same section; symbols that are not functions
/// (`ltmp*`, `Ltmp*`, `GCC_except_table*`, `l_*`, `L_*`) still end the previous one but
/// are not counted. Aliases at one address are counted once.
///
/// # Errors
/// See [`analyze`].
pub fn text_section(data: &[u8]) -> Result<TextSection, String> {
    let file = object::File::parse(data).map_err(|error| format!("cannot parse: {error}"))?;
    let format = file.format();
    let wanted = match format {
        BinaryFormat::MachO => "__text",
        BinaryFormat::Elf => ".text",
        other => return Err(format!("unsupported format {other:?}")),
    };
    let section = file
        .sections()
        .find(|s| {
            s.name() == Ok(wanted)
                && (format != BinaryFormat::MachO || s.segment_name() == Ok(Some("__TEXT")))
        })
        .ok_or_else(|| format!("no {wanted} section"))?;
    let (index, start, size) = (section.index(), section.address(), section.size());
    let end = start
        .checked_add(size)
        .ok_or_else(|| format!("{wanted} section runs past the end of the address space"))?;

    let mut symbols: Vec<(u64, u64, Cow<'_, str>, bool)> = Vec::new();
    for symbol in file.symbols() {
        if symbol.section_index() != Some(index) {
            continue;
        }
        // A name that is not UTF-8 still marks where a function starts.
        let Ok(bytes) = symbol.name_bytes() else {
            continue;
        };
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
        let name = match (format, name) {
            (BinaryFormat::MachO, Cow::Borrowed(name)) => {
                Cow::Borrowed(name.strip_prefix('_').unwrap_or(name))
            }
            (BinaryFormat::MachO, Cow::Owned(name)) => {
                Cow::Owned(name.strip_prefix('_').unwrap_or(&name).to_owned())
            }
            (_, name) => name,
        };
        let function = symbol.kind() == SymbolKind::Text && !is_label(&name);
        symbols.push((address, symbol.size(), name, function));
    }
    if format == BinaryFormat::MachO {
        // Mach-O has no sizes: each function runs to the next symbol.
        for symbol in &mut symbols {
            symbol.1 = u64::MAX;
        }
    }
    counted_functions(symbols, wanted, size, end)
}

/// Turns the symbols of one section, as `(address, size, name, function)`,
/// into the counted functions. Aliases at one address count once, and no
/// function reaches past the next symbol or the section `end`.
fn counted_functions(
    mut symbols: Vec<(u64, u64, Cow<'_, str>, bool)>,
    section: &str,
    section_bytes: u64,
    end: u64,
) -> Result<TextSection, String> {
    // Functions first at one address so an alias label does not hide them.
    symbols.sort_by(|a, b| a.0.cmp(&b.0).then(b.3.cmp(&a.3)).then(a.2.cmp(&b.2)));
    symbols.dedup_by_key(|s| s.0);

    let mut functions = Vec::new();
    for i in 0..symbols.len() {
        let (address, declared, _, function) = symbols[i];
        if !function {
            continue;
        }
        // Nothing may reach past the next symbol or the section end, so the
        // counted bytes never exceed the section even for broken sizes.
        let room = symbols.get(i + 1).map_or(end, |next| next.0) - address;
        let size = declared.min(room);
        if size == 0 {
            continue;
        }
        // Each name is taken once; a borrowed one is copied only here.
        functions.push(Function {
            name: std::mem::take(&mut symbols[i].2).into_owned(),
            address,
            size,
        });
    }
    if functions.is_empty() {
        return Err(format!(
            "no function symbols in {section} (stripped executable?)"
        ));
    }
    Ok(TextSection {
        name: section.to_owned(),
        bytes: section_bytes,
        functions,
    })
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
