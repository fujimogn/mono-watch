//! Function sizes, grouped by normalized symbol name.

use std::borrow::Cow;
use std::collections::HashMap;

use crate::group::{GROUPING_RULES, Keys, crate_of};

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
    pub(crate) grouping_rules: Option<u64>,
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

pub(crate) fn group_functions(text: TextSection<'_>, file_bytes: u64) -> Analysis {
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
        grouping_rules: Some(GROUPING_RULES),
        section,
        size_source: Some(size_source),
        text_bytes,
        file_bytes,
        counted_bytes: counted_bytes.min(text_bytes),
        groups,
    }
}
