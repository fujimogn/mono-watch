//! Turns a raw symbol into the key that groups monomorphized copies.

/// Returns the grouping key of a raw (already de-prefixed) symbol name.
///
/// Rust symbols are demangled without the hash and then lose their type
/// arguments, so every copy of one generic function shares one key in both
/// the v0 and the legacy mangling. Other symbols are returned unchanged.
#[must_use]
pub fn group_key(raw: &str) -> String {
    match rustc_demangle::try_demangle(raw) {
        Ok(demangled) => normalize(&format!("{demangled:#}")),
        Err(_) => raw.to_owned(),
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
pub fn crate_of(key: &str) -> String {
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

fn normalize(demangled: &str) -> String {
    strip_type_arguments(&normalize_braces(demangled))
}

/// Legacy writes `{{closure}}`, v0 writes `{closure#0}`; both become
/// `{closure}`. The same applies to shims such as `{shim:vtable#0}`.
fn normalize_braces(name: &str) -> String {
    let name = name.replace("{{", "{").replace("}}", "}");
    let mut out = String::with_capacity(name.len());
    let mut rest = name.as_str();
    while let Some(hash) = rest.find('#') {
        let digits = rest[hash + 1..]
            .find(|c: char| !c.is_ascii_digit())
            .unwrap_or(rest.len() - hash - 1);
        let after = hash + 1 + digits;
        if digits > 0 && rest[after..].starts_with('}') {
            out.push_str(&rest[..hash]);
        } else {
            out.push_str(&rest[..after]);
        }
        rest = &rest[after..];
    }
    out.push_str(rest);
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

#[cfg(test)]
mod tests;
