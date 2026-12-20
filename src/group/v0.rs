//! A v0 demangler that leaves out the type argument lists the group key
//! drops anyway.
//!
//! It follows the printer of `rustc-demangle` 0.1 (`{:#}`, the form without
//! the hash) step by step, so the text it writes is that output minus every
//! list that [`super::strip_type_arguments`] would remove. Those lists are
//! still parsed and checked as the reference prints them, but nothing is
//! formatted or written for them.
//!
//! Whenever the two outputs could disagree, it gives up and the caller takes
//! `rustc-demangle`: a symbol the reference rejects or prints with an error,
//! a symbol near its depth or size limit, a non-alphanumeric or punycode
//! identifier, a `<` or `>` inside a char or string constant, and a type
//! argument list after text that the stripper would not read as a path,
//! or right before the `}` of a constant. Of the symbols rustc writes, only
//! a `'<'` or `'>'` const argument takes one of those exits.

/// The reference's limit on nested paths, types, constants and backrefs.
const MAX_DEPTH: u32 = 500;
/// The reference's limit on the bytes it prints for one symbol.
const MAX_SIZE: usize = 1_000_000;
/// Bounds the cost of searching one symbol's backreference memo.
const MAX_SEEN: usize = 256;
/// More bound lifetimes than this in one binder is not a real symbol.
const MAX_BOUND_LIFETIMES: u64 = 1_000;
const U64_DECIMAL_DIGITS: usize = u64::MAX.ilog10() as usize + 1;

/// Writes the demangled `raw` without its type argument lists to `out`.
///
/// Returns `false`, with `out` in any state, when `raw` is not a v0 symbol
/// or the result might differ from `rustc-demangle` followed by the
/// stripper; the caller then demangles `raw` with `rustc-demangle`.
///
/// `seen` is scratch space kept between calls to save allocations.
pub(super) fn demangle(raw: &str, out: &mut String, seen: &mut Vec<Seen>) -> bool {
    out.clear();
    seen.clear();
    let mut symbol = raw;
    // ThinLTO's `.llvm.<hex>` ending is dropped before anything else. Most
    // symbols have no `.`, which is cheaper to look for than the word.
    if let Some(at) = symbol
        .contains('.')
        .then(|| symbol.find(".llvm."))
        .flatten()
    {
        let ending = &symbol[at + ".llvm.".len()..];
        if ending
            .bytes()
            .all(|b| matches!(b, b'A'..=b'F' | b'0'..=b'9' | b'@'))
        {
            symbol = &symbol[..at];
        }
    }
    let Some(inner) = symbol.strip_prefix("_R") else {
        return false;
    };
    if !inner.as_bytes().first().is_some_and(u8::is_ascii_uppercase) || !inner.is_ascii() {
        return false;
    }
    let mut printer = Printer {
        sym: inner.as_bytes(),
        source: inner,
        next: 0,
        depth: 0,
        deepest: 0,
        seen,
        print: true,
        emit: true,
        out,
        size: 0,
        bound_lifetimes: 0,
        skipped_until: usize::MAX,
    };
    if printer.path(true).is_err() || printer.size > MAX_SIZE {
        return false;
    }
    // The instantiating crate is checked but not printed.
    if printer.peek().is_some_and(|b| b.is_ascii_uppercase()) {
        printer.print = false;
        if printer.path(false).is_err() {
            return false;
        }
    }
    let suffix = &inner[printer.next..];
    if suffix.is_empty() {
        return true;
    }
    // Trailing words such as `.cold` stay; anything else makes the whole
    // symbol invalid.
    if suffix.starts_with('.') && suffix.bytes().all(|b| b.is_ascii_graphic()) {
        out.push_str(suffix);
        return true;
    }
    false
}

/// The demangling cannot be the reference's; fall back.
struct Bail;

type Step<T = ()> = Result<T, Bail>;

/// A backref target already printed without an error, with what printing
/// it again needs: no lifetime of it was out of range with
/// `bound_lifetimes` bound, it went `depth` levels deeper and counted
/// `size` bytes.
pub(super) struct Seen {
    at: usize,
    kind: Kind,
    bound_lifetimes: u32,
    depth: u32,
    size: usize,
}

/// What a backref target was printed as. A path and a constant print
/// `::` before their type arguments only in a value (`in_value`), so the
/// size differs and the two are kept apart.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Path { in_value: bool },
    Type,
    Const { in_value: bool },
    DynTrait,
}

struct Printer<'s, 'o> {
    sym: &'s [u8],
    /// `sym` as text, all ASCII.
    source: &'s str,
    next: usize,
    depth: u32,
    /// The largest `depth` so far.
    deepest: u32,
    seen: &'o mut Vec<Seen>,
    /// Whether the reference prints here (its `out` is `Some`). It does not
    /// inside an impl path or the instantiating crate, and then neither
    /// follows backrefs nor checks lifetimes.
    print: bool,
    /// Whether this text is written. It is not inside a list that the
    /// stripper removes.
    emit: bool,
    out: &'o mut String,
    /// Bytes the reference would have printed so far, or more.
    size: usize,
    bound_lifetimes: u32,
    /// The length of `out` where the last left-out list ended.
    skipped_until: usize,
}

impl<'s> Printer<'s, '_> {
    // Parsing, as the reference's `Parser`.

    fn peek(&self) -> Option<u8> {
        self.sym.get(self.next).copied()
    }

    fn eat(&mut self, byte: u8) -> bool {
        let found = self.peek() == Some(byte);
        if found {
            self.next += 1;
        }
        found
    }

    fn byte(&mut self) -> Step<u8> {
        let byte = self.peek().ok_or(Bail)?;
        self.next += 1;
        Ok(byte)
    }

    fn push_depth(&mut self) -> Step {
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            return Err(Bail);
        }
        self.deepest = self.deepest.max(self.depth);
        Ok(())
    }

    fn pop_depth(&mut self) {
        self.depth -= 1;
    }

    fn hex_nibbles(&mut self) -> Step<&'s str> {
        let start = self.next;
        loop {
            match self.byte()? {
                b'0'..=b'9' | b'a'..=b'f' => {}
                b'_' => return self.source.get(start..self.next - 1).ok_or(Bail),
                _ => return Err(Bail),
            }
        }
    }

    fn integer_62(&mut self) -> Step<u64> {
        if self.eat(b'_') {
            return Ok(0);
        }
        let mut value: u64 = 0;
        while !self.eat(b'_') {
            let digit = match self.byte()? {
                d @ b'0'..=b'9' => d - b'0',
                d @ b'a'..=b'z' => 10 + (d - b'a'),
                d @ b'A'..=b'Z' => 36 + (d - b'A'),
                _ => return Err(Bail),
            };
            value = value
                .checked_mul(62)
                .and_then(|v| v.checked_add(u64::from(digit)))
                .ok_or(Bail)?;
        }
        value.checked_add(1).ok_or(Bail)
    }

    fn opt_integer_62(&mut self, tag: u8) -> Step<u64> {
        if !self.eat(tag) {
            return Ok(0);
        }
        self.integer_62()?.checked_add(1).ok_or(Bail)
    }

    fn disambiguator(&mut self) -> Step<u64> {
        self.opt_integer_62(b's')
    }

    fn namespace(&mut self) -> Step<Option<&'s str>> {
        match self.byte()? {
            b'A'..=b'Z' => Ok(self.source.get(self.next - 1..self.next)),
            b'a'..=b'z' => Ok(None),
            _ => Err(Bail),
        }
    }

    /// An identifier, which must be ASCII letters, digits and `_` without
    /// punycode for this printer to write it.
    fn ident(&mut self) -> Step<Ident<'s>> {
        let punycode = self.eat(b'u');
        let mut len = usize::from(self.peek().filter(u8::is_ascii_digit).ok_or(Bail)? - b'0');
        self.next += 1;
        if len != 0 {
            while let Some(d) = self.peek().filter(u8::is_ascii_digit) {
                self.next += 1;
                len = len
                    .checked_mul(10)
                    .and_then(|l| l.checked_add(usize::from(d - b'0')))
                    .ok_or(Bail)?;
            }
        }
        self.eat(b'_');
        let start = self.next;
        self.next = self.next.checked_add(len).ok_or(Bail)?;
        let text = self.source.get(start..self.next).ok_or(Bail)?;
        if punycode {
            // The reference rejects an empty punycode part.
            let part = text
                .bytes()
                .rposition(|b| b == b'_')
                .map_or(text, |at| &text[at + 1..]);
            if part.is_empty() {
                return Err(Bail);
            }
        }
        Ok(Ident { text, punycode })
    }

    /// The position a backref points to, after the reference's checks.
    fn backref(&mut self) -> Step<usize> {
        let start = self.next - 1;
        let target = self.integer_62()?;
        if target >= start as u64 || self.depth + 1 > MAX_DEPTH {
            return Err(Bail);
        }
        usize::try_from(target).map_err(|_| Bail)
    }

    // Writing.

    fn put(&mut self, text: &str) {
        if self.print {
            self.size += text.len();
            if self.emit {
                self.out.push_str(text);
            }
        }
    }

    /// Counts `bound` bytes that are not written, so the size stays an
    /// upper bound of the reference's.
    fn skip(&mut self, bound: usize) {
        if self.print {
            self.size = self.size.saturating_add(bound);
        }
    }

    fn put_number(&mut self, value: u64) {
        if !self.print {
            return;
        }
        if self.emit {
            // Closures make this common; skip the formatter.
            let mut digits = [0u8; U64_DECIMAL_DIGITS];
            let mut start = digits.len();
            let mut rest = value;
            loop {
                start -= 1;
                digits[start] = b'0' + (rest % 10) as u8;
                rest /= 10;
                if rest == 0 {
                    break;
                }
            }
            let text = std::str::from_utf8(&digits[start..]).unwrap_or_default();
            self.size += text.len();
            self.out.push_str(text);
        } else {
            self.size += U64_DECIMAL_DIGITS;
        }
    }

    fn put_ident(&mut self, ident: &Ident<'_>) -> Step {
        if !self.print {
            return Ok(());
        }
        if ident.punycode || !is_word(ident.text) {
            return Err(Bail);
        }
        self.put(ident.text);
        Ok(())
    }

    fn put_quoted(&mut self, quote: char, chars: impl Iterator<Item = char>) -> Step {
        if !self.print {
            return Ok(());
        }
        let mut buffer = [0u8; 4];
        self.put(quote.encode_utf8(&mut buffer));
        for c in chars {
            // The stripper counts these; a written one could also open a
            // list the reference's output does not have.
            if c == '<' || c == '>' {
                return Err(Bail);
            }
            if matches!((quote, c), ('\'', '"') | ('"', '\'')) {
                self.put(c.encode_utf8(&mut buffer));
            } else if self.emit {
                for escaped in c.escape_debug() {
                    self.put(escaped.encode_utf8(&mut buffer));
                }
            } else {
                // `\u{10ffff}` is the longest escape.
                self.skip(10);
            }
        }
        self.put(quote.encode_utf8(&mut buffer));
        Ok(())
    }

    fn lifetime(&mut self, index: u64) -> Step {
        if !self.print {
            return Ok(());
        }
        let depth = match index {
            0 => None,
            _ => Some(
                u64::from(self.bound_lifetimes)
                    .checked_sub(index)
                    .ok_or(Bail)?,
            ),
        };
        // The name depends on the binders around it; count the longest,
        // `'_` and 20 digits, so that the size of a backref target does not.
        self.skip(2 + U64_DECIMAL_DIGITS);
        if self.emit {
            self.out.push('\'');
            match depth {
                None => self.out.push('_'),
                Some(depth @ 0..26) => {
                    self.out
                        .push(char::from(b'a' + u8::try_from(depth).map_err(|_| Bail)?));
                }
                Some(depth) => {
                    self.out.push('_');
                    let size = self.size;
                    self.put_number(depth);
                    self.size = size;
                }
            }
        }
        Ok(())
    }

    /// Before a type argument list is left out: the stripper must read the
    /// text written so far as a path, so that it removes the same list.
    /// `in_value` lists follow `::`, which it always reads so.
    ///
    /// This fast path accepts a narrower set of path endings than
    /// `strip_type_arguments`. Endings such as `>` and `]` use the fallback.
    /// Recheck this condition and the `}` check in `constant` when either
    /// normalization rule changes.
    fn open_list(&mut self, in_value: bool) -> Step {
        if !self.print || !self.emit || in_value {
            return Ok(());
        }
        let path_end = self
            .out
            .chars()
            .next_back()
            .is_some_and(|c| c.is_alphanumeric() || matches!(c, '_' | '}'));
        if path_end { Ok(()) } else { Err(Bail) }
    }

    /// Writes again after a left-out list.
    fn close_list(&mut self, emit: bool) {
        self.emit = emit;
        if emit {
            self.skipped_until = self.out.len();
        }
    }

    // Printing, as the reference's `Printer`.

    /// Prints what a backref points to, as the reference does.
    ///
    /// Inside a left-out list nothing is written, so printing a target again
    /// only repeats checks that cannot fail where they passed before: the
    /// same bytes parse the same way, and a lifetime in range stays in range
    /// under more binders. Only the depth and the size depend on where the
    /// target is printed, and those are added from the first time.
    fn backref_then(&mut self, kind: Kind, print: impl FnOnce(&mut Self) -> Step) -> Step {
        let target = self.backref()?;
        if !self.print {
            return Ok(());
        }
        // Backrefs can double the output at every level, written or not;
        // stop as soon as the reference would, not only at the end.
        if self.size > MAX_SIZE {
            return Err(Bail);
        }
        if !self.emit
            && let Some(seen) = self.seen.iter().find(|seen| {
                seen.at == target
                    && seen.kind == kind
                    && seen.bound_lifetimes <= self.bound_lifetimes
            })
        {
            let deepest = self.depth + 1 + seen.depth;
            if deepest > MAX_DEPTH {
                return Err(Bail);
            }
            self.deepest = self.deepest.max(deepest);
            // An open list of a `dyn` trait adds a `<` and a `>`.
            self.size = self.size.saturating_add(seen.size.saturating_add(2));
            return if self.size > MAX_SIZE {
                Err(Bail)
            } else {
                Ok(())
            };
        }
        let (next, depth, deepest, size) = (self.next, self.depth, self.deepest, self.size);
        self.next = target;
        self.depth += 1;
        self.deepest = self.depth;
        print(self)?;
        let bound_lifetimes = self.bound_lifetimes;
        if self.seen.len() < MAX_SEEN
            && !self.seen.iter().any(|seen| {
                seen.at == target && seen.kind == kind && seen.bound_lifetimes <= bound_lifetimes
            })
        {
            self.seen.push(Seen {
                at: target,
                kind,
                bound_lifetimes,
                depth: self.deepest - (depth + 1),
                size: self.size - size,
            });
        }
        self.next = next;
        self.depth = depth;
        self.deepest = self.deepest.max(deepest);
        Ok(())
    }

    fn in_binder(&mut self, body: impl FnOnce(&mut Self) -> Step) -> Step {
        let bound = self.opt_integer_62(b'G')?;
        if !self.print {
            return body(self);
        }
        if bound > MAX_BOUND_LIFETIMES {
            return Err(Bail);
        }
        let bound = u32::try_from(bound).map_err(|_| Bail)?;
        if bound > 0 {
            // `for<'a, 'b> `: the stripper removes `<'a, 'b>` after `for`.
            self.put("for");
            let emit = std::mem::replace(&mut self.emit, false);
            self.put("<");
            for i in 0..bound {
                if i > 0 {
                    self.put(", ");
                }
                self.bound_lifetimes += 1;
                self.lifetime(1)?;
            }
            self.put(">");
            self.close_list(emit);
            self.put(" ");
        }
        body(self)?;
        self.bound_lifetimes -= bound;
        Ok(())
    }

    fn list(&mut self, item: impl Fn(&mut Self) -> Step, separator: &str) -> Step<usize> {
        let mut count = 0;
        while !self.eat(b'E') {
            if self.size > MAX_SIZE {
                return Err(Bail);
            }
            if count > 0 {
                self.put(separator);
            }
            item(self)?;
            count += 1;
        }
        Ok(count)
    }

    fn path(&mut self, in_value: bool) -> Step {
        self.push_depth()?;
        let tag = self.byte()?;
        match tag {
            b'C' => {
                self.disambiguator()?;
                let name = self.ident()?;
                self.put_ident(&name)?;
            }
            b'N' => {
                let namespace = self.namespace()?;
                self.path(in_value)?;
                let disambiguator = self.disambiguator()?;
                let name = self.ident()?;
                match namespace {
                    Some(ns) => {
                        self.put("::{");
                        self.put(match ns {
                            "C" => "closure",
                            "S" => "shim",
                            other => other,
                        });
                        if !name.text.is_empty() {
                            self.put(":");
                            self.put_ident(&name)?;
                        }
                        self.put("#");
                        self.put_number(disambiguator);
                        self.put("}");
                    }
                    None => {
                        if !name.text.is_empty() {
                            self.put("::");
                            self.put_ident(&name)?;
                        }
                    }
                }
            }
            b'M' | b'X' | b'Y' => {
                if tag != b'Y' {
                    self.disambiguator()?;
                    let print = std::mem::replace(&mut self.print, false);
                    self.path(false)?;
                    self.print = print;
                }
                self.put("<");
                self.ty()?;
                if tag != b'M' {
                    self.put(" as ");
                    self.path(false)?;
                }
                self.put(">");
            }
            b'I' => {
                self.path(in_value)?;
                self.open_list(in_value)?;
                let emit = std::mem::replace(&mut self.emit, false);
                if in_value {
                    self.put("::");
                }
                self.put("<");
                self.list(Self::generic_arg, ", ")?;
                self.put(">");
                self.close_list(emit);
            }
            b'B' => self.backref_then(Kind::Path { in_value }, |this| this.path(in_value))?,
            _ => return Err(Bail),
        }
        self.pop_depth();
        Ok(())
    }

    fn generic_arg(&mut self) -> Step {
        if self.eat(b'L') {
            let index = self.integer_62()?;
            self.lifetime(index)
        } else if self.eat(b'K') {
            self.constant(false)
        } else {
            self.ty()
        }
    }

    fn ty(&mut self) -> Step {
        if self.eat(b'w') {
            self.put("#[splat] ");
        }
        let tag = self.byte()?;
        if let Some(basic) = basic_type(tag) {
            self.put(basic);
            return Ok(());
        }
        self.push_depth()?;
        match tag {
            b'R' | b'Q' => {
                self.put("&");
                if self.eat(b'L') {
                    let index = self.integer_62()?;
                    if index != 0 {
                        self.lifetime(index)?;
                        self.put(" ");
                    }
                }
                if tag != b'R' {
                    self.put("mut ");
                }
                self.ty()?;
            }
            b'P' | b'O' => {
                self.put(if tag == b'P' { "*const " } else { "*mut " });
                self.ty()?;
            }
            b'A' | b'S' => {
                self.put("[");
                self.ty()?;
                if tag == b'A' {
                    self.put("; ");
                    self.constant(true)?;
                }
                self.put("]");
            }
            b'T' => {
                self.put("(");
                if self.list(Self::ty, ", ")? == 1 {
                    self.put(",");
                }
                self.put(")");
            }
            b'F' => self.in_binder(Self::fn_type)?,
            b'D' => {
                self.put("dyn ");
                self.in_binder(|this| this.list(Self::dyn_trait, " + ").map(drop))?;
                if !self.eat(b'L') {
                    return Err(Bail);
                }
                let index = self.integer_62()?;
                if index != 0 {
                    self.put(" + ");
                    self.lifetime(index)?;
                }
            }
            b'B' => self.backref_then(Kind::Type, Self::ty)?,
            b'W' => {
                self.ty()?;
                self.put(" is ");
                self.pattern()?;
            }
            _ => {
                self.next -= 1;
                self.path(false)?;
            }
        }
        self.pop_depth();
        Ok(())
    }

    fn fn_type(&mut self) -> Step {
        let is_unsafe = self.eat(b'U');
        let abi = if self.eat(b'K') {
            if self.eat(b'C') {
                Some("C")
            } else {
                let abi = self.ident()?;
                if abi.text.is_empty() || abi.punycode {
                    return Err(Bail);
                }
                Some(abi.text)
            }
        } else {
            None
        };
        if is_unsafe {
            self.put("unsafe ");
        }
        if let Some(abi) = abi {
            if !is_word(abi) {
                return Err(Bail);
            }
            self.put("extern \"");
            for (i, part) in abi.split('_').enumerate() {
                if i > 0 {
                    self.put("-");
                }
                self.put(part);
            }
            self.put("\" ");
        }
        self.put("fn(");
        self.list(Self::ty, ", ")?;
        self.put(")");
        if !self.eat(b'u') {
            self.put(" -> ");
            self.ty()?;
        }
        Ok(())
    }

    /// Prints the trait path and returns whether its argument list is open.
    fn path_maybe_open_generics(&mut self) -> Step<bool> {
        if self.eat(b'B') {
            let mut open = false;
            self.backref_then(Kind::DynTrait, |this| {
                open = this.path_maybe_open_generics()?;
                Ok(())
            })?;
            Ok(open)
        } else if self.eat(b'I') {
            self.path(false)?;
            self.open_list(false)?;
            // `dyn_trait` writes again when the list closes.
            self.emit = false;
            self.put("<");
            self.list(Self::generic_arg, ", ")?;
            Ok(true)
        } else {
            self.path(false)?;
            Ok(false)
        }
    }

    fn dyn_trait(&mut self) -> Step {
        let emit = self.emit;
        let mut open = self.path_maybe_open_generics()?;
        while self.eat(b'p') {
            if open {
                self.put(", ");
            } else {
                self.open_list(false)?;
                self.emit = false;
                self.put("<");
                open = true;
            }
            let name = self.ident()?;
            self.put_ident(&name)?;
            self.put(" = ");
            if self.eat(b'K') {
                self.constant(false)?;
            } else {
                self.ty()?;
            }
        }
        if open {
            self.put(">");
        }
        self.close_list(emit);
        Ok(())
    }

    fn pattern(&mut self) -> Step {
        match self.byte()? {
            b'R' => {
                self.constant(false)?;
                self.put("..=");
                self.constant(false)?;
            }
            b'O' => {
                self.push_depth()?;
                self.pattern()?;
                while !self.eat(b'E') {
                    self.put(" | ");
                    self.pattern()?;
                }
                self.pop_depth();
            }
            b'N' => self.put("!null"),
            _ => return Err(Bail),
        }
        Ok(())
    }

    fn constant(&mut self, in_value: bool) -> Step {
        let tag = self.byte()?;
        self.push_depth()?;
        let mut braced = false;
        let mut open_brace = |this: &mut Self| {
            if !in_value {
                braced = true;
                this.put("{");
            }
        };
        match tag {
            b'p' => self.put("_"),
            b'h' | b't' | b'm' | b'y' | b'o' | b'j' => self.unsigned()?,
            b'a' | b's' | b'l' | b'x' | b'n' | b'i' => {
                if self.eat(b'n') {
                    self.put("-");
                }
                self.unsigned()?;
            }
            b'b' => match parse_unsigned(self.hex_nibbles()?) {
                Some(0) => self.put("false"),
                Some(1) => self.put("true"),
                _ => return Err(Bail),
            },
            b'c' => {
                let c = parse_unsigned(self.hex_nibbles()?)
                    .and_then(|v| u32::try_from(v).ok())
                    .and_then(char::from_u32)
                    .ok_or(Bail)?;
                self.put_quoted('\'', std::iter::once(c))?;
            }
            b'e' => {
                open_brace(self);
                self.put("*");
                self.string()?;
            }
            b'R' | b'Q' => {
                if tag == b'R' && self.eat(b'e') {
                    self.string()?;
                } else {
                    open_brace(self);
                    self.put(if tag == b'R' { "&" } else { "&mut " });
                    self.constant(true)?;
                }
            }
            b'A' => {
                open_brace(self);
                self.put("[");
                self.list(|this| this.constant(true), ", ")?;
                self.put("]");
            }
            b'T' => {
                open_brace(self);
                self.put("(");
                if self.list(|this| this.constant(true), ", ")? == 1 {
                    self.put(",");
                }
                self.put(")");
            }
            b'V' => {
                open_brace(self);
                self.path(true)?;
                match self.byte()? {
                    b'U' => {}
                    b'T' => {
                        self.put("(");
                        self.list(|this| this.constant(true), ", ")?;
                        self.put(")");
                    }
                    b'S' => {
                        self.put(" { ");
                        self.list(
                            |this| {
                                this.disambiguator()?;
                                let name = this.ident()?;
                                this.put_ident(&name)?;
                                this.put(": ");
                                this.constant(true)
                            },
                            ", ",
                        )?;
                        self.put(" }");
                    }
                    _ => return Err(Bail),
                }
            }
            b'B' => self.backref_then(Kind::Const { in_value }, |this| this.constant(in_value))?,
            _ => return Err(Bail),
        }
        if braced {
            // After a left-out list, the reference's `}}` would only meet
            // once the stripper has run, and the normalizer runs before it.
            if self.print && self.emit && self.out.len() == self.skipped_until {
                return Err(Bail);
            }
            self.put("}");
        }
        self.pop_depth();
        Ok(())
    }

    fn unsigned(&mut self) -> Step {
        let nibbles = self.hex_nibbles()?;
        match parse_unsigned(nibbles) {
            Some(value) => self.put_number(value),
            None => {
                self.put("0x");
                self.put(nibbles);
            }
        }
        Ok(())
    }

    fn string(&mut self) -> Step {
        let nibbles = self.hex_nibbles()?;
        if nibbles.len() % 2 != 0 {
            return Err(Bail);
        }
        let bytes: Vec<u8> = nibbles
            .as_bytes()
            .as_chunks::<2>()
            .0
            .iter()
            .map(|&[high, low]| (hex_value(high) << 4) | hex_value(low))
            .collect();
        let text = std::str::from_utf8(&bytes).map_err(|_| Bail)?;
        self.put_quoted('"', text.chars())
    }
}

struct Ident<'s> {
    text: &'s str,
    punycode: bool,
}

fn basic_type(tag: u8) -> Option<&'static str> {
    Some(match tag {
        b'b' => "bool",
        b'c' => "char",
        b'e' => "str",
        b'u' => "()",
        b'a' => "i8",
        b's' => "i16",
        b'l' => "i32",
        b'x' => "i64",
        b'n' => "i128",
        b'i' => "isize",
        b'h' => "u8",
        b't' => "u16",
        b'm' => "u32",
        b'y' => "u64",
        b'o' => "u128",
        b'j' => "usize",
        b'f' => "f32",
        b'd' => "f64",
        b'z' => "!",
        b'p' => "_",
        b'v' => "...",
        _ => return None,
    })
}

/// ASCII letters, digits and `_`.
fn is_word(text: &str) -> bool {
    text.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

fn hex_value(nibble: u8) -> u8 {
    match nibble {
        b'0'..=b'9' => nibble - b'0',
        _ => nibble - b'a' + 10,
    }
}

/// The value of lowercase hex nibbles, or `None` past 64 bits.
fn parse_unsigned(nibbles: &str) -> Option<u64> {
    let nibbles = nibbles.as_bytes();
    let start = nibbles
        .iter()
        .position(|&b| b != b'0')
        .unwrap_or(nibbles.len());
    let nibbles = &nibbles[start..];
    if nibbles.len() > 16 {
        return None;
    }
    Some(
        nibbles
            .iter()
            .fold(0, |value, &b| (value << 4) | u64::from(hex_value(b))),
    )
}

#[cfg(test)]
mod tests;
