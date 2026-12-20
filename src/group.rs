//! Turns a raw symbol into the key that groups monomorphized copies.

use std::fmt::Write as _;

mod v0;

/// Increment when the same input can produce different group keys,
/// membership, crate attribution, symbol selection, or size assignment.
/// Formatting and cache layout do not affect this revision.
pub(crate) const GROUPING_RULES: u64 = 1;

pub(crate) const STD_CRATE: &str = "std";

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
    omitted_runs: Vec<usize>,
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
            omitted_runs,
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
        strip_type_arguments(braces, key, frames, omitted_runs);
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
        return STD_CRATE.to_owned();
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
        "core" | "alloc" | STD_CRATE => STD_CRATE.to_owned(),
        name => name.to_owned(),
    }
}

/// The report's replacement for a recorded crate in the trait view.
pub(crate) fn trait_attribution(key: &str) -> Option<&str> {
    let Some(inner) = key.strip_prefix('<') else {
        return (!key.contains("::")).then_some("?");
    };
    match outer_trait_crate(inner) {
        Some("core" | "alloc" | STD_CRATE) => Some(STD_CRATE),
        attributed => attributed,
    }
}

/// Returns no replacement for an inherent path, and "?" for ambiguous names.
fn outer_trait_crate(inner: &str) -> Option<&str> {
    let mut depth = 0usize;
    let mut previous = ' ';
    let mut trait_start = None;
    for (at, character) in inner.char_indices() {
        match character {
            '<' => depth += 1,
            '>' if previous == '-' => {}
            '>' if depth == 0 => {
                if !inner[at + 1..]
                    .strip_prefix("::")
                    .is_some_and(|method| !method.is_empty())
                {
                    return Some("?");
                }
                let start = trait_start?;
                return Some(trait_path_crate(&inner[start..at]).unwrap_or("?"));
            }
            '>' => depth -= 1,
            ' ' if depth == 0 && inner[at..].starts_with(" as ") => {
                if trait_start.replace(at + " as ".len()).is_some() {
                    return Some("?");
                }
            }
            _ => {}
        }
        previous = character;
    }
    Some("?")
}

fn trait_path_crate(path: &str) -> Option<&str> {
    let (root, rest) = path.strip_prefix("::").unwrap_or(path).split_once("::")?;
    let mut characters = root.chars();
    (!rest.is_empty()
        && characters
            .next()
            .is_some_and(|c| c == '_' || c.is_alphabetic())
        && characters.all(|c| c == '_' || c.is_alphanumeric())
        && !matches!(root, "crate" | "self" | "Self" | "super"))
    .then_some(root)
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
    strip_type_arguments(&braces, &mut key, &mut Vec::new(), &mut Vec::new());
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

/// Writes the name without its type argument lists. Unqualified opening
/// brackets are marked in place and removed together, so closing deeply
/// nested frames never moves their text repeatedly.
fn strip_type_arguments(
    name: &str,
    out: &mut String,
    frames: &mut Vec<Frame>,
    omitted_runs: &mut Vec<usize>,
) {
    out.clear();
    frames.clear();
    if !name.contains('<') {
        out.push_str(name);
        return;
    }
    let mut output = std::mem::take(out).into_bytes();
    let source = name.as_bytes();
    let mut skipped = false;
    let mut at = 0;
    while at < source.len() {
        let text_start = frames.last().map_or(0, |frame| frame.open + 1);
        match source[at] {
            b'<' => {
                let (last, colon_pair) = {
                    let mut suffix = visible_back(&output, omitted_runs, text_start);
                    let last = suffix.next();
                    let colon_pair = match last {
                        Some((_, b':')) => suffix
                            .next()
                            .and_then(|(at, byte)| (byte == b':').then_some(at)),
                        _ => None,
                    };
                    (last, colon_pair)
                };
                let last_char = last.and_then(|(end, _)| {
                    // An erased ASCII bracket never splits a UTF-8 code point.
                    let start = output[text_start..=end]
                        .iter()
                        .rposition(|&byte| byte & 0xc0 != 0x80)?
                        + text_start;
                    std::str::from_utf8(&output[start..=end])
                        .ok()?
                        .chars()
                        .next()
                });
                if colon_pair.is_some()
                    || last_char.is_some_and(|ch| {
                        ch.is_alphanumeric() || matches!(ch, '_' | '>' | ']' | '}')
                    })
                {
                    let Some(end) = argument_end(source, at) else {
                        output.extend_from_slice(&source[at..]);
                        break;
                    };
                    if let Some(colon) = colon_pair {
                        output.truncate(colon);
                    }
                    at = end + 1;
                    continue;
                }
                frames.push(Frame {
                    open: output.len(),
                    qualified: false,
                });
                output.push(b'<');
                at += 1;
            }
            b'>' => {
                if at > 0 && source[at - 1] == b'-' {
                    output.push(b'>');
                } else if let Some(frame) = frames.pop() {
                    if frame.qualified {
                        output.push(b'>');
                    } else if output.len() == frame.open + 1 {
                        output.pop();
                    } else {
                        if omitted_runs.len() < name.len() {
                            omitted_runs.resize(name.len(), 0);
                        }
                        omit_bracket(&mut output, omitted_runs, frame.open);
                        skipped = true;
                    }
                } else {
                    output.push(b'>');
                }
                at += 1;
            }
            _ => {
                let end = source[at..]
                    .iter()
                    .position(|&byte| matches!(byte, b'<' | b'>'))
                    .map_or(source.len(), |offset| at + offset);
                let text = &source[at..end];
                if let Some(frame) = frames.last_mut()
                    && !frame.qualified
                {
                    let marker = b" as ";
                    frame.qualified = text.windows(marker.len()).any(|window| window == marker)
                        || (1..marker.len()).any(|prefix| {
                            text.starts_with(&marker[prefix..])
                                && visible_back(&output, omitted_runs, text_start)
                                    .zip(marker[..prefix].iter().rev())
                                    .take_while(|((_, byte), expected)| byte == *expected)
                                    .count()
                                    == prefix
                        });
                }
                output.extend_from_slice(text);
                at = end;
            }
        }
    }
    if skipped {
        output.retain(|&byte| byte != OMIT);
    }
    *out = String::from_utf8(output).expect("copies only whole UTF-8 characters");
}

const OMIT: u8 = 0xff; // Cannot appear in UTF-8.

// Each omitted run's endpoints point to one another. Between two visible
// bytes a backwards scan encounters at most one omitted run, however deep
// the nesting was. Truncation happens at a visible byte, outside a run.
fn omit_bracket(output: &mut [u8], runs: &mut [usize], at: usize) {
    let start = if at > 0 && output[at - 1] == OMIT {
        runs[at - 1]
    } else {
        at
    };
    let end = if output.get(at + 1) == Some(&OMIT) {
        runs[at + 1]
    } else {
        at
    };
    output[at] = OMIT;
    runs[start] = end;
    runs[end] = start;
}

fn visible_back<'a>(
    output: &'a [u8],
    runs: &'a [usize],
    start: usize,
) -> impl Iterator<Item = (usize, u8)> + 'a {
    let mut end = output.len();
    std::iter::from_fn(move || {
        while end > start {
            end -= 1;
            let byte = output[end];
            if byte != OMIT {
                return Some((end, byte));
            }
            end = runs[end];
        }
        None
    })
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
