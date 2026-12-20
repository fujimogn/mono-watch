//! Turns a raw symbol into the key that groups monomorphized copies.

use std::fmt::Write as _;

mod v0;

/// Returns the grouping key of a raw (already de-prefixed) symbol name.
///
/// Rust symbols are demangled without the hash and then lose their type
/// arguments, so every copy of one generic function shares one key in both
/// the v0 and the legacy mangling, and in readable names with `::<` type
/// arguments. Other symbols are returned unchanged.
#[cfg(test)]
#[must_use]
pub(crate) fn group_key(raw: &str) -> String {
    Keys::default().key(raw).to_owned()
}

/// Buffers reused across many [`group_key`] calls, so one key costs no
/// allocation.
#[derive(Default)]
pub(crate) struct Keys {
    demangled: String,
    braces: String,
    key: String,
    frames: Vec<Frame>,
    seen: Vec<v0::Seen>,
}

impl Keys {
    /// The grouping key of `raw`, valid until the next call.
    pub(crate) fn key(&mut self, raw: &str) -> &str {
        let Self {
            demangled,
            braces,
            key,
            frames,
            seen,
        } = self;
        // A v0 symbol is written without the type argument lists that are
        // stripped below; other Rust symbols take the full demangling. A
        // name that does not demangle (a Windows PDB procedure, which is
        // already readable) is normalized the same way; C symbols have
        // nothing to normalize.
        let name = if v0::demangle(raw, demangled, seen) {
            demangled.as_str()
        } else {
            match rustc_demangle::try_demangle(raw) {
                Ok(symbol) => {
                    demangled.clear();
                    // The alternate form leaves out the hash.
                    let _ = write!(demangled, "{symbol:#}");
                    demangled.as_str()
                }
                Err(_) => raw,
            }
        };
        normalize_braces(name, braces);
        strip_type_arguments(braces, key, frames);
        key
    }
}

/// Returns the crate of a group key, with the standard library crates folded
/// into `std`.
///
/// It is the first path segment of the key. For `<A as B>::f` it is the crate
/// of `A`, unless `A` has no path (a primitive, slice or tuple of them), in
/// which case the impl lives with the trait `B`. Inherent methods of slices,
/// arrays, tuples and pointers (`[T; N]::map`) belong to `std`. A tuple as
/// `Self` (`<(A, B) as Tr>`) counts toward the crate of its first element
/// unless that element is a primitive, in which case the trait decides.
#[must_use]
pub(crate) fn crate_of(key: &str) -> String {
    if key.starts_with(['[', '(', '&', '*']) {
        // Inherent methods of slices, arrays, tuples and pointers live in core.
        return "std".to_owned();
    }
    let subject = qualified_parts(key).map_or(key, |(self_type, trait_path)| {
        let head = first_path(self_type);
        let ident = head.trim_start_matches(|c: char| c.is_alphanumeric() || c == '_');
        if ident.starts_with("::") {
            self_type
        } else {
            trait_path
        }
    });
    let path = first_path(subject);
    let end = path
        .find(|c: char| !(c.is_alphanumeric() || c == '_'))
        .unwrap_or(path.len());
    match &path[..end] {
        "" => "?".to_owned(),
        "core" | "alloc" | "std" => "std".to_owned(),
        name => name.to_owned(),
    }
}

/// Splits `<A as B>::rest` into `A` and `B`.
fn qualified_parts(key: &str) -> Option<(&str, &str)> {
    let inner = key.strip_prefix('<')?;
    let mut depth = 0usize;
    let mut previous = ' ';
    for (at, c) in inner.char_indices() {
        match c {
            '<' => depth += 1,
            '>' if previous == '-' => {}
            '>' if depth == 0 => return inner[..at].split_once(" as "),
            '>' => depth -= 1,
            _ => {}
        }
        previous = c;
    }
    None
}

/// Drops reference, pointer, `dyn`, `impl` and bracket prefixes.
fn first_path(mut text: &str) -> &str {
    loop {
        let trimmed = text.trim_start_matches(['<', '&', '*', '(', '[', ' ']);
        let trimmed = ["mut ", "const ", "dyn ", "impl "]
            .iter()
            .find_map(|prefix| trimmed.strip_prefix(prefix))
            .unwrap_or(trimmed);
        if trimmed.len() == text.len() {
            return text;
        }
        text = trimmed;
    }
}

#[cfg(test)]
pub(crate) fn normalize(name: &str) -> String {
    let (mut braces, mut key) = (String::new(), String::new());
    normalize_braces(name, &mut braces);
    strip_type_arguments(&braces, &mut key, &mut Vec::new());
    key
}

/// Legacy closures have no ordinal. Keep the ordinal in v0 closure names,
/// while continuing to drop the indices on other markers such as shims.
fn normalize_braces(name: &str, out: &mut String) {
    out.clear();
    if !name.contains(['{', '}', '#']) {
        out.push_str(name);
        return;
    }
    // One pass over the bytes, the same result as replacing `{{` with `{`,
    // then `}}` with `}`, then dropping non-closure indices: a run of
    // n braces becomes (n + 1) / 2 of them, and `#` and its digits are
    // dropped when a `}` follows them, except in `{closure#...}`. Only ASCII bytes are cut at, so
    // every slice is on a character boundary.
    let bytes = name.as_bytes();
    let (mut at, mut start) = (0, 0);
    while at < bytes.len() {
        match bytes[at] {
            brace @ (b'{' | b'}') => {
                out.push_str(&name[start..at]);
                let run = bytes[at..].iter().take_while(|&&b| b == brace).count();
                for _ in 0..run.div_ceil(2) {
                    out.push(char::from(brace));
                }
                at += run;
                start = at;
            }
            b'#' => {
                let digits = bytes[at + 1..]
                    .iter()
                    .take_while(|b| b.is_ascii_digit())
                    .count();
                let after = at + 1 + digits;
                if digits > 0
                    && bytes.get(after) == Some(&b'}')
                    && !name[..at].ends_with("{closure")
                {
                    out.push_str(&name[start..at]);
                    start = after;
                }
                at = after;
            }
            _ => at += 1,
        }
    }
    out.push_str(&name[start..]);
}

/// An open `<` that is not a type argument list: where it sits in the output
/// and whether ` as ` was seen inside it.
struct Frame {
    open: usize,
    qualified: bool,
}

/// Writes `name` without its type argument lists to `out`.
///
/// One pass with an explicit stack, so deep nesting costs no call stack.
/// Each open `<A ...>` that is not a type argument list is written as it is
/// and gets a frame; when it closes it is kept as `<A as B>` or the `<` is
/// taken out again, leaving `A`. A frame's text is the output after its `<`.
/// All delimiters are ASCII, so the scan is over bytes and copies whole
/// characters.
fn strip_type_arguments(name: &str, out: &mut String, frames: &mut Vec<Frame>) {
    out.clear();
    frames.clear();
    let bytes = name.as_bytes();
    let arrow = |at: usize| at > 0 && bytes[at - 1] == b'-';
    let mut i = 0;
    while i < bytes.len() {
        let text_start = frames.last().map_or(0, |frame| frame.open + 1);
        match bytes[i] {
            b'<' => {
                let text = &out[text_start..];
                let arguments = text.ends_with("::")
                    || text
                        .chars()
                        .next_back()
                        .is_some_and(|p| p.is_alphanumeric() || matches!(p, '_' | '>' | ']' | '}'));
                if arguments {
                    let Some(end) = argument_end(bytes, i) else {
                        out.push_str(&name[i..]);
                        break;
                    };
                    if text.ends_with("::") {
                        out.truncate(out.len() - 2);
                    }
                    i = end + 1;
                    continue;
                }
                frames.push(Frame {
                    open: out.len(),
                    qualified: false,
                });
                out.push('<');
                i += 1;
            }
            b'>' if !arrow(i) && !frames.is_empty() => {
                let frame = frames.pop().expect("a frame is open");
                if frame.qualified {
                    out.push('>');
                } else {
                    out.remove(frame.open);
                }
                i += 1;
            }
            byte => {
                let width = match byte {
                    0x00..=0x7f => 1,
                    0xf0..=0xff => 4,
                    0xe0..=0xef => 3,
                    _ => 2,
                };
                out.push_str(&name[i..i + width]);
                i += width;
                if byte == b' '
                    && out[text_start..].ends_with(" as ")
                    && let Some(frame) = frames.last_mut()
                {
                    frame.qualified = true;
                }
            }
        }
    }
    // Unclosed frames keep their `<`, as they were written.
}

/// Index of the `>` that closes the type argument list opened at `open`.
fn argument_end(bytes: &[u8], open: usize) -> Option<usize> {
    let mut depth = 0usize;
    for (at, &byte) in bytes.iter().enumerate().skip(open) {
        match byte {
            b'<' => depth += 1,
            b'>' if at > 0 && bytes[at - 1] == b'-' => {}
            b'>' => {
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

#[cfg(test)]
mod tests;
