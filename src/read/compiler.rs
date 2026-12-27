//! Best-effort compiler observations from the executable's own metadata.

use std::borrow::Cow;
use std::path::{Path, PathBuf};

use gimli::{DwarfSections, EndianSlice, Reader as _, RunTimeEndian};
use object::{BinaryFormat, Object, ObjectSection};

/// A unique Rust compiler version observed in executable metadata.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DetectedRustc {
    version: String,
    source: &'static str,
}

impl DetectedRustc {
    pub(crate) fn new(version: &str, source: &'static str) -> Self {
        Self {
            version: version.to_owned(),
            source,
        }
    }

    /// The reported compiler version, including a pre-release suffix if present.
    #[must_use]
    pub fn version(&self) -> &str {
        &self.version
    }

    /// The metadata source: `dwarf`, `dsym`, or `elf-comment`.
    #[must_use]
    pub fn source(&self) -> &'static str {
        self.source
    }
}

pub(super) fn detect(data: &[u8], binary: &Path) -> Option<DetectedRustc> {
    let file = object::File::parse(data).ok()?;
    let mut observation = None;
    match file.format() {
        BinaryFormat::Elf => {
            observe_dwarf(&file, "dwarf", &mut observation)?;
            if let Some(comment) = file.section_by_name(".comment") {
                for value in comment.data().ok()?.split(|&byte| byte == 0) {
                    observe(value, "elf-comment", &mut observation)?;
                }
            }
        }
        BinaryFormat::MachO => {
            observe_dwarf(&file, "dwarf", &mut observation)?;
            if let Some(uuid) = file.mach_uuid().ok().flatten()
                && let Some(data) = read_dsym(binary)
                && let Ok(dsym) = object::File::parse(data.as_slice())
                && dsym.mach_uuid() == Ok(Some(uuid))
            {
                observe_dwarf(&dsym, "dsym", &mut observation)?;
            }
        }
        _ => return None,
    }
    observation
}

fn read_dsym(binary: &Path) -> Option<Vec<u8>> {
    let mut sibling = binary.as_os_str().to_owned();
    sibling.push(".dSYM");
    let companion = PathBuf::from(sibling)
        .join("Contents/Resources/DWARF")
        .join(binary.file_name()?);
    if !companion.is_file() {
        return None;
    }
    std::fs::read(companion).ok()
}

fn observe_dwarf(
    file: &object::File<'_>,
    source: &'static str,
    observation: &mut Option<DetectedRustc>,
) -> Option<()> {
    if file.section_by_name(".debug_info").is_none() {
        return Some(());
    }
    let sections = DwarfSections::load(|id: gimli::SectionId| {
        file.section_by_name(id.name())
            .map_or(Ok(Cow::Borrowed(&[][..])), |section| {
                section.uncompressed_data()
            })
    })
    .ok()?;
    let endian = if file.is_little_endian() {
        RunTimeEndian::Little
    } else {
        RunTimeEndian::Big
    };
    let dwarf = sections.borrow(|section| EndianSlice::new(section, endian));
    let mut headers = dwarf.units();
    while let Some(header) = headers.next().ok()? {
        let unit = dwarf.unit(header).ok()?;
        if let Some(entry) = unit.entries().next_dfs().ok()?
            && let Some(attribute) = entry.attr_value(gimli::DW_AT_producer)
        {
            let value = dwarf.attr_string(&unit, attribute).ok()?;
            observe(&value.to_slice().ok()?, source, observation)?;
        }
    }
    Some(())
}

/// Keeps the first source on agreement, and rejects any distinct Rust version.
fn observe(
    bytes: &[u8],
    source: &'static str,
    observation: &mut Option<DetectedRustc>,
) -> Option<()> {
    let Some(version) = rustc_version(bytes) else {
        return Some(());
    };
    if let Some(prior) = observation {
        return (prior.version == version).then_some(());
    }
    *observation = Some(DetectedRustc::new(version, source));
    Some(())
}

fn rustc_version(bytes: &[u8]) -> Option<&str> {
    let value = std::str::from_utf8(bytes).ok()?.trim();
    let version = value
        .strip_prefix("clang LLVM (rustc version ")
        .or_else(|| value.strip_prefix("rustc version "))
        .or_else(|| value.strip_prefix("rustc "))?
        .split_ascii_whitespace()
        .next()?
        .trim_end_matches(')');
    let mut parts = version.splitn(2, '-');
    let mut core = parts.next()?.split('.');
    for _ in 0..3 {
        let part = core.next()?;
        if part.is_empty() || !part.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
    }
    if core.next().is_some()
        || parts.next().is_some_and(|suffix| {
            suffix.is_empty()
                || !suffix
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b".-".contains(&b))
        })
    {
        return None;
    }
    Some(version)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unrelated_producers_are_ignored_and_conflicting_rust_versions_are_rejected() {
        let mut result = None;
        assert!(observe(b"GCC: (GNU) 15.1", "elf-comment", &mut result).is_some());
        assert!(observe(b"clang LLVM 21.2.1", "dwarf", &mut result).is_some());
        assert_eq!(result, None);
        assert!(
            observe(
                b"clang LLVM (rustc version 1.101.0-nightly (abc))",
                "dwarf",
                &mut result
            )
            .is_some()
        );
        assert!(
            observe(
                b"rustc version 1.101.0-nightly (abc)",
                "elf-comment",
                &mut result
            )
            .is_some()
        );
        assert_eq!(result.as_ref().unwrap().source(), "dwarf");
        assert!(observe(b"rustc version 1.100.1", "elf-comment", &mut result).is_none());
    }
}
