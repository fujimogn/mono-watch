//! Reads the load commands of a thin dSYM before opening any DWARF ranges.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use gimli::{DwarfSections, RunTimeEndian, SectionId};
use object::macho::{MH_DSYM, MachHeader32, MachHeader64};
use object::read::macho::{MachHeader, Section, Segment};
use object::{Endian, Endianness};

use super::{DetectedRustc, observe_dwarf_sections};

const MAX_LOAD_COMMAND_BYTES: usize = 1024 * 1024;
const MAX_DWARF_BYTES: u64 = 32 * 1024 * 1024;

pub(super) fn observe(
    binary: &Path,
    is_64: bool,
    uuid: [u8; 16],
    observation: &mut Option<DetectedRustc>,
) -> Option<()> {
    let mut sibling = binary.as_os_str().to_owned();
    sibling.push(".dSYM");
    let companion = PathBuf::from(sibling)
        .join("Contents/Resources/DWARF")
        .join(binary.file_name()?);
    if !companion.is_file() {
        return Some(());
    }
    let mut file = File::open(companion).ok()?;
    if is_64 {
        observe_file::<MachHeader64<Endianness>>(&mut file, uuid, observation)
    } else {
        observe_file::<MachHeader32<Endianness>>(&mut file, uuid, observation)
    }
}

fn observe_file<M: MachHeader>(
    file: &mut (impl Read + Seek),
    uuid: [u8; 16],
    observation: &mut Option<DetectedRustc>,
) -> Option<()> {
    let header_size = size_of::<M>();
    let mut header_data = vec![0; header_size];
    file.read_exact(&mut header_data).ok()?;
    let header = M::parse(header_data.as_slice(), 0).ok()?;
    let endian = header.endian().ok()?;
    if header.filetype(endian) != MH_DSYM {
        return Some(());
    }
    let command_size = usize::try_from(header.sizeofcmds(endian)).ok()?;
    if command_size > MAX_LOAD_COMMAND_BYTES {
        return None;
    }
    header_data.resize(header_size + command_size, 0);
    file.read_exact(&mut header_data[header_size..]).ok()?;

    let header_data = header_data.as_slice();
    let header = M::parse(header_data, 0).ok()?;
    if header.uuid(endian, header_data, 0).ok()? != Some(uuid) {
        return Some(());
    }
    let mut commands = header.load_commands(endian, header_data, 0).ok()?;
    let mut ranges = Vec::new();
    while let Some(command) = commands.next().ok()? {
        if let Some((segment, data)) = M::Segment::from_command(command).ok()?
            && segment.name() == b"__DWARF"
        {
            let sections = segment.sections(endian, data).ok()?;
            for range in segment.section_offsets(endian, sections) {
                ranges.push(range.ok()?);
            }
        }
    }
    let mut budget = MAX_DWARF_BYTES;
    let sections = DwarfSections::load(|id| -> Result<Vec<u8>, ()> {
        if !matches!(
            id,
            SectionId::DebugAbbrev
                | SectionId::DebugAddr
                | SectionId::DebugInfo
                | SectionId::DebugLine
                | SectionId::DebugLineStr
                | SectionId::DebugStr
                | SectionId::DebugStrOffsets
        ) {
            return Ok(Vec::new());
        }
        let name = &id.name().as_bytes()[1..];
        // Mach-O reserves the first two of its 16 name bytes for "__".
        let name = &name[..name.len().min(14)];
        for &(section, offset) in &ranges {
            if section.name().strip_prefix(b"__") == Some(name) {
                let size = section.file_size(endian).ok_or(())?;
                budget = budget.checked_sub(size).ok_or(())?;
                let mut data = vec![0; usize::try_from(size).map_err(|_| ())?];
                file.seek(SeekFrom::Start(offset)).map_err(|_| ())?;
                file.read_exact(&mut data).map_err(|_| ())?;
                return Ok(data);
            }
        }
        Ok(Vec::new())
    })
    .ok()?;
    let endian = if endian.is_little_endian() {
        RunTimeEndian::Little
    } else {
        RunTimeEndian::Big
    };
    observe_dwarf_sections(&sections, endian, "dsym", observation)
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use object::macho::{LC_SEGMENT_64, LC_UUID, MH_MAGIC_64};

    use super::*;

    #[test]
    fn mismatched_uuid_and_over_budget_ranges_stop_before_debug_data() {
        type Header = MachHeader64<Endianness>;
        let mut file = vec![0; 208];
        let put32 = |file: &mut [u8], at, value: u32| {
            file[at..at + 4].copy_from_slice(&value.to_le_bytes());
        };
        put32(&mut file, 0, MH_MAGIC_64);
        put32(&mut file, 12, MH_DSYM.0);
        put32(&mut file, 16, 2);
        put32(&mut file, 20, 176);
        put32(&mut file, 32, LC_UUID.0);
        put32(&mut file, 36, 24);
        file[40..56].fill(1);
        put32(&mut file, 56, LC_SEGMENT_64.0);
        put32(&mut file, 60, 152);
        file[64..71].copy_from_slice(b"__DWARF");
        put32(&mut file, 120, 1);
        file[128..140].copy_from_slice(b"__debug_info");
        file[168..176].copy_from_slice(&(MAX_DWARF_BYTES + 1).to_le_bytes());
        put32(&mut file, 176, 208);

        for (uuid, expected) in [([0; 16], Some(())), ([1; 16], None)] {
            let mut probe = Cursor::new(file.as_slice());
            assert_eq!(
                observe_file::<Header>(&mut probe, uuid, &mut None),
                expected
            );
            assert_eq!(probe.position(), 208);
        }

        put32(&mut file, 20, u32::MAX);
        let mut probe = Cursor::new(file.as_slice());
        assert_eq!(observe_file::<Header>(&mut probe, [1; 16], &mut None), None);
        assert_eq!(probe.position(), 32);
    }
}
