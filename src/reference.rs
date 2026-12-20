//! Slower reference implementations kept to check the production code.
//! Group keys include the closure ordinal rule introduced in 0.2.1.

use std::collections::BTreeMap;

use object::{BinaryFormat, Object, ObjectSection, ObjectSymbol, SymbolKind};

use crate::analysis::{Analysis, Function, Group, SizeSource, TextSection};
use crate::group::crate_of;
use crate::record::Record;

pub(crate) fn group_key(raw: &str) -> String {
    match rustc_demangle::try_demangle(raw) {
        Ok(demangled) => normalize(&format!("{demangled:#}")),
        Err(_) => normalize(raw),
    }
}

pub(crate) fn normalize(demangled: &str) -> String {
    strip_type_arguments(&normalize_braces(demangled))
}

/// Fold doubled braces and remove indices at closing braces except for closures.
fn normalize_braces(name: &str) -> String {
    let name = name.replace("{{", "{").replace("}}", "}");
    let mut out = String::with_capacity(name.len());
    for part in name.split_inclusive('}') {
        if let Some((prefix, index)) = part
            .strip_suffix('}')
            .and_then(|body| body.rsplit_once('#'))
            && !index.is_empty()
            && index.bytes().all(|byte| byte.is_ascii_digit())
            && !prefix.ends_with("{closure")
        {
            out.push_str(prefix);
            out.push('}');
        } else {
            out.push_str(part);
        }
    }
    out
}

fn strip_type_arguments(name: &str) -> String {
    // One pass with an explicit stack, so deep nesting costs neither stack
    // nor quadratic time. Each open `<A ...>` that is not a type argument list
    // gets a frame; it is kept as `<A as B>` or unwrapped to `A` when closed.
    struct Frame {
        text: String,
        qualified: bool,
    }
    let chars: Vec<char> = name.chars().collect();
    let mut frames = vec![Frame {
        text: String::with_capacity(name.len()),
        qualified: false,
    }];
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        let arrow = c == '>' && i > 0 && chars[i - 1] == '-';
        let nested = frames.len() > 1;
        let top = frames.last_mut().expect("the outer frame stays");
        if c == '<' {
            let arguments = top.text.ends_with("::")
                || top
                    .text
                    .chars()
                    .last()
                    .is_some_and(|p| p.is_alphanumeric() || matches!(p, '_' | '>' | ']' | '}'));
            if arguments {
                let Some(end) = argument_end(&chars, i) else {
                    top.text.extend(&chars[i..]);
                    break;
                };
                if top.text.ends_with("::") {
                    let len = top.text.len() - 2;
                    top.text.truncate(len);
                }
                i = end + 1;
                continue;
            }
            frames.push(Frame {
                text: String::new(),
                qualified: false,
            });
        } else if c == '>' && !arrow && nested {
            let inner = frames.pop().expect("more than one frame");
            let parent = frames.last_mut().expect("the outer frame stays");
            if inner.qualified {
                parent.text.push('<');
                parent.text.push_str(&inner.text);
                parent.text.push('>');
            } else {
                parent.text.push_str(&inner.text);
            }
        } else {
            top.text.push(c);
            if c == ' ' && top.text.ends_with(" as ") {
                top.qualified = true;
            }
        }
        i += 1;
    }
    // Unclosed frames are written back as they were.
    while frames.len() > 1 {
        let inner = frames.pop().expect("more than one frame");
        let parent = frames.last_mut().expect("the outer frame stays");
        parent.text.push('<');
        parent.text.push_str(&inner.text);
    }
    frames.pop().expect("the outer frame").text
}

/// Index of the `>` that closes the type argument list opened at `open`.
fn argument_end(chars: &[char], open: usize) -> Option<usize> {
    let mut depth = 0usize;
    for (offset, &c) in chars[open..].iter().enumerate() {
        let at = open + offset;
        match c {
            '<' => depth += 1,
            '>' if at > 0 && chars[at - 1] == '-' => {}
            '>' => {
                depth -= 1;
                if depth == 0 {
                    return Some(at);
                }
            }
            _ => {}
        }
    }
    None
}

/// `text_section` for ELF and Mach-O as it was.
pub(crate) fn text_section(data: &[u8]) -> Result<TextSection<'static>, String> {
    let file = object::File::parse(data).map_err(|error| format!("cannot parse: {error}"))?;
    let format = file.format();
    let (wanted, size_source) = match format {
        BinaryFormat::MachO => ("__text", SizeSource::NextSymbol),
        BinaryFormat::Elf => (".text", SizeSource::SymbolSize),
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
        // An Arm/AArch64 ELF mapping symbol (`$x`, `$d.1`, ...): STT_NOTYPE,
        // and not a function. Written here apart from the reader on purpose.
        if format == BinaryFormat::Elf
            && symbol.kind() == object::SymbolKind::Unknown
            && name.first() == Some(&b'$')
            && matches!(name.get(1), Some(b'a' | b't' | b'd' | b'x'))
            && matches!(name.get(2), None | Some(b'.'))
        {
            continue;
        }
        let name = String::from_utf8_lossy(name);
        let address = symbol.address();
        if address < start || address >= end {
            continue;
        }
        let function = symbol.kind() == SymbolKind::Text
            && (format != BinaryFormat::MachO || !is_label(&name));
        let name = match format {
            BinaryFormat::MachO => name.strip_prefix('_').unwrap_or(&name),
            _ => &name,
        };
        symbols.push((address, symbol.size(), name.to_owned(), function));
    }
    if format == BinaryFormat::MachO {
        // Mach-O has no sizes: each function runs to the next symbol.
        for symbol in &mut symbols {
            symbol.1 = u64::MAX;
        }
    }
    counted_functions(symbols, wanted, size_source, size, end)
}
fn counted_functions(
    mut symbols: Vec<(u64, u64, String, bool)>,
    section: &str,
    size_source: SizeSource,
    section_bytes: u64,
    end: u64,
) -> Result<TextSection<'static>, String> {
    // Functions first at one address so an alias label does not hide them.
    symbols.sort_by(|a, b| a.0.cmp(&b.0).then(b.3.cmp(&a.3)).then(a.2.cmp(&b.2)));
    symbols.dedup_by_key(|s| s.0);

    let mut functions = Vec::new();
    for (i, (address, declared, name, function)) in symbols.iter().enumerate() {
        if !function {
            continue;
        }
        // Nothing may reach past the next symbol or the section end, so the
        // counted bytes never exceed the section even for broken sizes.
        let room = symbols.get(i + 1).map_or(end, |next| next.0) - address;
        let size = (*declared).min(room);
        if size == 0 {
            continue;
        }
        functions.push(Function {
            name: std::borrow::Cow::Owned(name.clone()),
            address: *address,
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
        size_source,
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

/// `analyze` as it was, on an already read text section.
pub(crate) fn group(text: TextSection<'_>, file_bytes: u64) -> Analysis {
    let mut groups: BTreeMap<String, (u64, u64)> = BTreeMap::new();
    let mut counted_bytes = 0;
    for function in &text.functions {
        let entry = groups.entry(group_key(&function.name)).or_default();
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
        grouping_rules: Some(crate::group::GROUPING_RULES),
        section: text.name,
        size_source: Some(text.size_source),
        text_bytes: text.bytes,
        file_bytes,
        counted_bytes: counted_bytes.min(text.bytes),
        groups,
    }
}

/// The record JSON as it was written: through `serde_json::Value`.
pub(crate) fn json(record: &Record) -> String {
    serde_json::to_string(&record.to_json()).expect("a Value always serializes")
}

#[cfg(test)]
mod tests;
