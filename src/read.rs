//! Reads the text section and the function symbols of an executable.

use std::collections::BTreeMap;

use object::{BinaryFormat, Object, ObjectSection, ObjectSymbol, SymbolKind};

use crate::group::{crate_of, group_key};

/// What one executable contains, grouped by function.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Analysis {
    /// `__text` on Mach-O, `.text` on ELF.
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
    /// `__text` on Mach-O, `.text` on ELF.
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
    let TextSection {
        name: section,
        bytes: text_bytes,
        functions,
    } = text_section(data)?;
    let mut groups: BTreeMap<String, (u64, u64)> = BTreeMap::new();
    let mut counted_bytes = 0;
    for function in &functions {
        let entry = groups.entry(group_key(&function.name)).or_default();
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
    Ok(Analysis {
        section,
        text_bytes,
        file_bytes: data.len() as u64,
        counted_bytes: counted_bytes.min(text_bytes),
        groups,
    })
}

/// Lists the counted functions of the text section.
///
/// ELF uses each `STT_FUNC` size, cut at the next symbol and the section end. Mach-O has no sizes, so a function runs to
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

    let mut symbols: Vec<(u64, u64, String, bool)> = Vec::new();
    for symbol in file.symbols() {
        if symbol.section_index() != Some(index) {
            continue;
        }
        // A name that is not UTF-8 still marks where a function starts.
        let Ok(name) = symbol.name_bytes() else {
            continue;
        };
        let name = String::from_utf8_lossy(name);
        let address = symbol.address();
        if address < start || address >= end {
            continue;
        }
        let name = match format {
            BinaryFormat::MachO => name.strip_prefix('_').unwrap_or(&name),
            _ => &name,
        };
        let function = symbol.kind() == SymbolKind::Text && !is_label(name);
        symbols.push((address, symbol.size(), name.to_owned(), function));
    }
    // Functions first at one address so an alias label does not hide them.
    symbols.sort_by(|a, b| a.0.cmp(&b.0).then(b.3.cmp(&a.3)).then(a.2.cmp(&b.2)));
    symbols.dedup_by_key(|s| s.0);

    let mut functions = Vec::new();
    for (i, (address, elf_size, name, function)) in symbols.iter().enumerate() {
        if !function {
            continue;
        }
        // Nothing may reach past the next symbol or the section end, so the
        // counted bytes never exceed the section even for broken sizes.
        let room = symbols.get(i + 1).map_or(end, |next| next.0) - address;
        let size = match format {
            BinaryFormat::MachO => room,
            _ => (*elf_size).min(room),
        };
        if size == 0 {
            continue;
        }
        functions.push(Function {
            name: name.clone(),
            address: *address,
            size,
        });
    }
    if functions.is_empty() {
        return Err(format!(
            "no function symbols in {wanted} (stripped executable?)"
        ));
    }
    Ok(TextSection {
        name: wanted.to_owned(),
        bytes: size,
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

#[cfg(test)]
mod fixture;
#[cfg(test)]
mod tests;
