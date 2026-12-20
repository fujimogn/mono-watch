//! Writes minimal relocatable ELF (x86_64, aarch64) and Mach-O (arm64) files for the
//! reader tests, so the tests need no object writer dependency.

/// An ELF section header: name offset, type, flags, file offset, size, link,
/// info and entry size.
type SectionHeader = (u32, u32, u64, usize, usize, u32, u32, u64);

/// A symbol: name, offset in its section, ELF size, function or data, and
/// whether it is in the text section (otherwise the data section).
pub type Sym = (&'static [u8], u64, u64, bool, bool);

const DATA_LEN: usize = 64;

pub fn elf(text_len: usize, symbols: &[Sym]) -> Vec<u8> {
    elf_for(62, text_len, symbols)
}

/// An ELF file for the machine `machine` (`e_machine`: 62 x86_64, 183
/// aarch64).
pub fn elf_for(machine: u16, text_len: usize, symbols: &[Sym]) -> Vec<u8> {
    let mut strtab = vec![0u8];
    let mut symtab = vec![0u8; 24];
    for &(name, value, size, function, in_text) in symbols {
        let name_offset = u32::try_from(strtab.len()).expect("small");
        strtab.extend(name);
        strtab.push(0);
        symtab.extend(name_offset.to_le_bytes());
        // STB_LOCAL and STT_FUNC or STT_OBJECT; an ELF mapping symbol
        // (`$x`, `$d`, ...) is STT_NOTYPE, as the assembler writes it.
        let kind = if name.starts_with(b"$") {
            0
        } else if function {
            2
        } else {
            1
        };
        symtab.push(kind);
        symtab.push(0);
        symtab.extend(u16::from(if in_text { 1u8 } else { 2 }).to_le_bytes());
        symtab.extend(value.to_le_bytes());
        symtab.extend(size.to_le_bytes());
    }
    let shstrtab = b"\0.text\0.data\0.symtab\0.strtab\0.shstrtab\0";
    let text_off = 64;
    let data_off = text_off + text_len;
    let symtab_off = data_off + DATA_LEN;
    let strtab_off = symtab_off + symtab.len();
    let shstrtab_off = strtab_off + strtab.len();
    let sh_off = (shstrtab_off + shstrtab.len()).next_multiple_of(8);

    let mut out = Vec::new();
    out.extend([0x7f, b'E', b'L', b'F', 2, 1, 1, 0]);
    out.extend([0; 8]);
    out.extend(1u16.to_le_bytes()); // ET_REL
    out.extend(machine.to_le_bytes());
    out.extend(1u32.to_le_bytes());
    out.extend(0u64.to_le_bytes()); // entry
    out.extend(0u64.to_le_bytes()); // phoff
    out.extend((sh_off as u64).to_le_bytes());
    out.extend(0u32.to_le_bytes());
    out.extend(64u16.to_le_bytes());
    out.extend([0; 4]); // phentsize, phnum
    out.extend(64u16.to_le_bytes());
    out.extend(6u16.to_le_bytes());
    out.extend(5u16.to_le_bytes());
    out.resize(text_off, 0);
    out.resize(data_off, 0xd5);
    out.resize(symtab_off, 0);
    out.extend(&symtab);
    out.extend(&strtab);
    out.extend(shstrtab);
    out.resize(sh_off, 0);
    let sections: [SectionHeader; 6] = [
        (0, 0, 0, 0, 0, 0, 0, 0),
        (1, 1, 6, text_off, text_len, 0, 0, 0), // .text PROGBITS AX
        (7, 1, 3, data_off, DATA_LEN, 0, 0, 0), // .data PROGBITS WA
        (
            13,
            2,
            0,
            symtab_off,
            symtab.len(),
            4,
            (symbols.len() + 1) as u32,
            24,
        ),
        (21, 3, 0, strtab_off, strtab.len(), 0, 0, 0),
        (29, 3, 0, shstrtab_off, shstrtab.len(), 0, 0, 0),
    ];
    for (name, kind, flags, offset, size, link, info, entsize) in sections {
        out.extend(name.to_le_bytes());
        out.extend(kind.to_le_bytes());
        out.extend(flags.to_le_bytes());
        out.extend(0u64.to_le_bytes()); // addr
        out.extend((offset as u64).to_le_bytes());
        out.extend((size as u64).to_le_bytes());
        out.extend(link.to_le_bytes());
        out.extend(info.to_le_bytes());
        out.extend(1u64.to_le_bytes());
        out.extend(entsize.to_le_bytes());
    }
    out
}

pub fn macho(text_len: usize, symbols: &[Sym]) -> Vec<u8> {
    const HEADER: usize = 32;
    const SEGMENT: usize = 72 + 2 * 80;
    const SYMTAB_CMD: usize = 24;
    let text_off = HEADER + SEGMENT + SYMTAB_CMD;
    let data_off = text_off + text_len;
    let sym_off = data_off + DATA_LEN;
    let mut strtab = vec![0u8];
    let mut nlist = Vec::new();
    for &(name, value, _, external_name, in_text) in symbols {
        let name_offset = u32::try_from(strtab.len()).expect("small");
        if external_name {
            strtab.push(b'_');
        }
        strtab.extend(name);
        strtab.push(0);
        nlist.extend(name_offset.to_le_bytes());
        nlist.push(0x0e); // N_SECT
        nlist.push(if in_text { 1 } else { 2 });
        nlist.extend(0u16.to_le_bytes());
        let base = if in_text { 0 } else { text_len as u64 };
        nlist.extend((base + value).to_le_bytes());
    }
    let str_off = sym_off + nlist.len();

    let mut out = Vec::new();
    for word in [
        0xfeed_facf_u32,
        0x0100_000c,
        0,
        1,
        2,
        (SEGMENT + SYMTAB_CMD) as u32,
        0,
        0,
    ] {
        out.extend(word.to_le_bytes());
    }
    out.extend(0x19u32.to_le_bytes()); // LC_SEGMENT_64
    out.extend((SEGMENT as u32).to_le_bytes());
    out.extend([0; 16]);
    for value in [
        0,
        (text_len + DATA_LEN) as u64,
        text_off as u64,
        (text_len + DATA_LEN) as u64,
    ] {
        out.extend(value.to_le_bytes());
    }
    for word in [7u32, 7, 2, 0] {
        out.extend(word.to_le_bytes());
    }
    let sections = [
        (b"__text", b"__TEXT", 0, text_len, text_off, 0x8000_0400_u32),
        (b"__data", b"__DATA", text_len, DATA_LEN, data_off, 0),
    ];
    for (name, segment, addr, size, offset, flags) in sections {
        let mut padded = [0u8; 16];
        padded[..6].copy_from_slice(name);
        out.extend(padded);
        let mut padded = [0u8; 16];
        padded[..6].copy_from_slice(segment);
        out.extend(padded);
        out.extend((addr as u64).to_le_bytes());
        out.extend((size as u64).to_le_bytes());
        for word in [offset as u32, 2, 0, 0, flags, 0, 0, 0] {
            out.extend(word.to_le_bytes());
        }
    }
    for word in [
        2u32,
        24,
        sym_off as u32,
        symbols.len() as u32,
        str_off as u32,
        strtab.len() as u32,
    ] {
        out.extend(word.to_le_bytes()); // LC_SYMTAB
    }
    out.resize(data_off, 0xd5);
    out.resize(sym_off, 0);
    out.extend(&nlist);
    out.extend(&strtab);
    out
}
