//! Best-effort compiler observations from the executable's own metadata.

use std::borrow::Cow;

use gimli::{AttributeValue, DwarfSections, EndianSlice, Reader as _, RunTimeEndian, SectionId};
use object::{BinaryFormat, Object, ObjectSection};

/// A Rust compiler version observed in the artifact's readable metadata.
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

    /// The metadata source: `dwarf` or `elf-comment`.
    #[must_use]
    pub fn source(&self) -> &'static str {
        self.source
    }
}

pub(super) fn detect(data: &[u8]) -> Option<DetectedRustc> {
    let file = object::File::parse(data).ok()?;
    let mut observation = None;
    match file.format() {
        BinaryFormat::Elf => {
            observe_dwarf(&file, &mut observation)?;
            if let Some(comment) = file.section_by_name(".comment") {
                observe_elf_comment(comment.data().ok()?, &mut observation)?;
            }
        }
        BinaryFormat::MachO => observe_dwarf(&file, &mut observation)?,
        _ => return None,
    }
    observation
}

fn observe_elf_comment(data: &[u8], observation: &mut Option<DetectedRustc>) -> Option<()> {
    if !data.is_empty() && !data.ends_with(b"\0") {
        return None;
    }
    for value in data.split(|&byte| byte == 0) {
        observe(value, "elf-comment", observation)?;
    }
    Some(())
}

fn observe_dwarf(file: &object::File<'_>, observation: &mut Option<DetectedRustc>) -> Option<()> {
    if file.section_by_name(".debug_info").is_none() {
        return Some(());
    }
    let sections = load_producer_sections(|id| {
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
    observe_dwarf_sections(&sections, endian, observation)
}

fn load_producer_sections<T: Default, E>(
    mut load: impl FnMut(SectionId) -> Result<T, E>,
) -> Result<DwarfSections<T>, E> {
    DwarfSections::load(|id| match id {
        SectionId::DebugAbbrev
        | SectionId::DebugInfo
        | SectionId::DebugStr
        | SectionId::DebugLineStr => load(id),
        _ => Ok(T::default()),
    })
}

fn observe_dwarf_sections(
    sections: &DwarfSections<impl AsRef<[u8]>>,
    endian: RunTimeEndian,
    observation: &mut Option<DetectedRustc>,
) -> Option<()> {
    let dwarf = sections.borrow(|section| EndianSlice::new(section.as_ref(), endian));
    let mut headers = dwarf.units();
    while let Some(header) = headers.next().ok()? {
        // A full Unit opens the line program. The producer only needs the root DIE.
        let abbreviations = dwarf.abbreviations(&header).ok()?;
        let mut entries = header.entries(&abbreviations);
        let entry = entries.next_dfs().ok()??;
        let Some(attribute) = entry.attr_value(gimli::DW_AT_producer) else {
            continue;
        };
        // Indexed strings need validation against the unit's own offset table.
        if matches!(attribute, AttributeValue::DebugStrOffsetsIndex(_)) {
            continue;
        }
        let value = dwarf.attr_line_string(attribute).ok()?;
        observe(&value.to_slice().ok()?, "dwarf", observation)?;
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
    if version.len() > 128 {
        return None;
    }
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

    fn length_prefixed(data: &[u8]) -> Vec<u8> {
        let length = u32::try_from(data.len()).unwrap().to_le_bytes();
        [length.as_slice(), data].concat()
    }

    #[test]
    fn producer_observation_does_not_load_a_malformed_line_program() {
        let body = [
            &[4, 0, 0, 0, 0, 0, 8, 1][..],
            b"rustc version 1.101.0\0",
            &[0; 4],
        ]
        .concat();
        let info = length_prefixed(&body);
        // A compilation unit with DW_AT_producer and DW_AT_stmt_list (offset zero).
        let abbrev = [1, 0x11, 0, 0x25, 0x08, 0x10, 0x17, 0, 0, 0];
        // DWARF 5 declares 1,048,576 file names but contains only an unterminated path.
        let mut line_header = vec![1, 1, 1, 0, 1, 1, 0, 0, 1, 1, 8, 0x80, 0x80, 0x40];
        line_header.resize(4096, b'x');
        let mut line_body = vec![5, 0, 8, 0];
        line_body.extend(u32::try_from(line_header.len()).unwrap().to_le_bytes());
        line_body.extend(line_header);
        let malformed_line = length_prefixed(&line_body);
        let mut loaded_line = false;
        let sections = load_producer_sections(|id| -> Result<&[u8], ()> {
            Ok(match id {
                SectionId::DebugInfo => &info,
                SectionId::DebugAbbrev => &abbrev,
                SectionId::DebugLine => {
                    loaded_line = true;
                    &malformed_line
                }
                _ => &[],
            })
        })
        .unwrap();
        let mut observed = None;
        assert!(observe_dwarf_sections(&sections, RunTimeEndian::Little, &mut observed).is_some());
        assert_eq!(observed.unwrap().version(), "1.101.0");
        assert!(!loaded_line);
    }

    #[test]
    fn producer_observation_skips_a_dwarf_five_string_index() {
        let info = length_prefixed(&[5, 0, 1, 8, 0, 0, 0, 0, 1, 0, 8, 0, 0, 0]);
        // DW_AT_producer uses DW_FORM_strx1 and DW_AT_str_offsets_base points past the header.
        let abbrev = [1, 0x11, 0, 0x25, 0x25, 0x72, 0x17, 0, 0, 0];
        let offsets = [8, 0, 0, 0, 5, 0, 0, 0, 0, 0, 0, 0];
        let mut loaded_offsets = false;
        let sections = load_producer_sections(|id| -> Result<&[u8], ()> {
            Ok(match id {
                SectionId::DebugInfo => &info,
                SectionId::DebugAbbrev => &abbrev,
                SectionId::DebugStrOffsets => {
                    loaded_offsets = true;
                    &offsets
                }
                SectionId::DebugStr => b"rustc version 1.101.0\0",
                _ => &[],
            })
        })
        .unwrap();
        let mut observed = None;
        assert!(observe_dwarf_sections(&sections, RunTimeEndian::Little, &mut observed).is_some());
        assert_eq!(observed, None);
        assert!(!loaded_offsets);
        assert!(observe_elf_comment(b"rustc version 1.100.1\0", &mut observed).is_some());
        assert_eq!(observed, Some(DetectedRustc::new("1.100.1", "elf-comment")));
    }

    #[test]
    fn producer_observation_checks_direct_string_offsets() {
        for (form, string_section) in [(0x0e, SectionId::DebugStr), (0x1f, SectionId::DebugLineStr)]
        {
            let abbrev = [1, 0x11, 0, 0x25, form, 0, 0, 0];
            for offset in [0u8, 64] {
                let info = length_prefixed(&[5, 0, 1, 8, 0, 0, 0, 0, 1, offset, 0, 0, 0]);
                let sections = load_producer_sections(|id| -> Result<&[u8], ()> {
                    Ok(match id {
                        SectionId::DebugInfo => &info,
                        SectionId::DebugAbbrev => &abbrev,
                        id if id == string_section => b"rustc version 1.101.0\0",
                        _ => &[],
                    })
                })
                .unwrap();
                let mut observed = None;
                let expected = (offset == 0).then(|| DetectedRustc::new("1.101.0", "dwarf"));
                let result =
                    observe_dwarf_sections(&sections, RunTimeEndian::Little, &mut observed);
                assert_eq!(result.is_some(), expected.is_some());
                assert_eq!(observed, expected);
            }
        }
    }

    #[test]
    fn elf_comments_require_a_complete_terminator_and_agreement() {
        let mut result = None;
        assert!(
            observe_elf_comment(b"rustc version 1.101.0\0GCC: (GNU) 15.1\0", &mut result).is_some()
        );
        assert_eq!(result.unwrap().version(), "1.101.0");

        let mut result = None;
        assert!(observe_elf_comment(b"rustc version 1.101.0", &mut result).is_none());
        assert!(result.is_none());
        assert!(
            observe_elf_comment(
                b"rustc version 1.101.0\0rustc version 1.100.1\0",
                &mut result
            )
            .is_none()
        );
    }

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
