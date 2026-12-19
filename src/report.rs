//! The report of one executable: a table for people, JSON for programs.

use std::fmt::Write as _;

use crate::compare::Comparison;
use crate::error::Error;
use crate::read::Analysis;
use crate::record::Record;

/// What is known about the record to compare with.
#[derive(Clone, Copy, Debug)]
#[non_exhaustive]
pub enum Base<'a> {
    /// No base was asked for.
    NotGiven,
    /// No record of the commit under the same conditions.
    Missing { commit: &'a str },
    /// A record exists but cannot be used (broken file, other schema).
    Unreadable { commit: &'a str, error: &'a Error },
    Found {
        commit: &'a str,
        comparison: &'a Comparison,
    },
}

impl Base<'_> {
    fn comparison(&self) -> Option<&Comparison> {
        match self {
            Self::Found { comparison, .. } => Some(comparison),
            _ => None,
        }
    }
}

/// What the report shows. Build it from `RenderOptions::default()` and set
/// the fields you need; new fields come with a default.
#[derive(Clone, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub struct RenderOptions {
    /// Rows in the table of duplicated functions; 0 shows every row.
    pub top: usize,
    /// Rows in the table of increases; 0 shows every row.
    pub top_increase: usize,
    /// Crates counted as the caller's own. `-` and `_` are the same here,
    /// so a package name (`my-app`) and a crate name (`my_app`) both work.
    pub own_crates: Vec<String>,
}

impl Default for RenderOptions {
    fn default() -> Self {
        Self {
            top: 20,
            top_increase: 5,
            own_crates: Vec::new(),
        }
    }
}

/// `top <n>`, or `all` when `n` is 0.
fn count_label(n: usize) -> String {
    if n == 0 {
        "all".to_owned()
    } else {
        format!("top {n}")
    }
}

/// `n` rows, or every row when `n` is 0.
fn rows(n: usize) -> usize {
    if n == 0 { usize::MAX } else { n }
}

/// Renders the human report of one executable.
#[must_use]
pub fn render_text(head: &Record, base: Base<'_>, options: &RenderOptions) -> String {
    let (top, top_increase) = (options.top, options.top_increase);
    let a = &head.analysis;
    let mut out = String::new();
    let comparison = base.comparison();
    let base_text = match base {
        Base::Found { commit, .. } => format!("base {}", short(commit)),
        Base::Missing { commit } => format!("base: missing ({})", short(commit)),
        Base::Unreadable { commit, error } => {
            format!("base: unreadable ({}): {}", short(commit), error.report())
        }
        Base::NotGiven => "base: none".to_owned(),
    };
    let c = &head.conditions;
    let _ = write!(out, "mono-watch: {}", c.name);
    match (c.triple.is_empty(), c.rustc.is_empty()) {
        (false, false) => {
            let _ = write!(out, " ({}, rustc {})", c.triple, c.rustc);
        }
        (false, true) => {
            let _ = write!(out, " ({})", c.triple);
        }
        (true, false) => {
            let _ = write!(out, " (rustc {})", c.rustc);
        }
        (true, true) => {}
    }
    let _ = writeln!(out, "\n  {base_text}");
    let delta = comparison.map_or(String::new(), |c| {
        format!(
            " ({} B, {})",
            signed_bytes(c.text_delta()),
            percent(c.text_delta(), c.text_before)
        )
    });
    let _ = writeln!(
        out,
        "  {} {} B{delta}  file {} B  in functions {:.1}%",
        a.section,
        bytes(a.text_bytes),
        bytes(a.file_bytes),
        ratio(a.counted_bytes, a.text_bytes)
    );
    let split = breakdown(a, &options.own_crates);
    let own = if options.own_crates.is_empty() {
        "own (not given, counted as deps)".to_owned()
    } else {
        format!("own {} B", bytes(split.own))
    };
    let _ = writeln!(
        out,
        "  breakdown: {own}  deps {} B  std {} B  unattributed {} B",
        bytes(split.dependencies),
        bytes(split.standard),
        bytes(split.unattributed)
    );
    if let Some(c) = comparison {
        let _ = writeln!(out, "  {} increases", count_label(top_increase));
        let increases: Vec<_> = c
            .changes
            .iter()
            .filter(|x| x.delta() > 0)
            .take(rows(top_increase))
            .collect();
        if increases.is_empty() {
            let _ = writeln!(out, "    (no function grew)");
        }
        for change in increases {
            let mark = if change.before_copies == 0 {
                "  [NEW]"
            } else {
                ""
            };
            let _ = writeln!(
                out,
                "    {:>10} B  {:>7}  {}  copies {}→{}{mark}",
                signed_bytes(change.delta()),
                percent(change.delta(), change.before_bytes),
                change.key,
                change.before_copies,
                change.after_copies
            );
        }
        let removed = c.changes.iter().filter(|x| x.after_copies == 0).count();
        if removed > 0 {
            let _ = writeln!(out, "    [DEL] functions removed: {removed}");
        }
        let _ = writeln!(
            out,
            "    {:>10} B           [inlined or unattributed]",
            signed_bytes(c.unattributed_delta)
        );
    }
    let _ = writeln!(
        out,
        "  {} duplicated (2+ copies, by total size)",
        count_label(top)
    );
    let _ = writeln!(
        out,
        "    {:>10}  {:>6}  {:>6}  name",
        "total B", "copies", "share"
    );
    for group in a.groups.iter().filter(|g| g.copies > 1).take(rows(top)) {
        let _ = writeln!(
            out,
            "    {:>10}  {:>6}  {:>5.1}%  {}",
            bytes(group.bytes),
            group.copies,
            ratio(group.bytes, a.text_bytes),
            group.key
        );
    }
    let _ = writeln!(
        out,
        "  note: sizes are st_size on ELF and the PDB procedure length on Windows (both cut at the next symbol), and the distance to the next symbol on Mach-O (approximate). Inlined copies are not counted; for more, see -Zprint-mono-items (nightly) or cargo llvm-lines."
    );
    out
}

/// The first 9 digits of a commit hash; any other label stays whole.
fn short(commit: &str) -> &str {
    if commit.len() > 9 && commit.bytes().all(|b| b.is_ascii_hexdigit()) {
        &commit[..9]
    } else {
        commit
    }
}

fn bytes(value: u64) -> String {
    let digits = value.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

fn signed_bytes(value: i64) -> String {
    let sign = if value < 0 { '-' } else { '+' };
    format!("{sign}{}", bytes(value.unsigned_abs()))
}

fn percent(delta: i64, before: u64) -> String {
    if before == 0 {
        return "-".to_owned();
    }
    #[allow(clippy::cast_precision_loss, reason = "a display ratio")]
    let value = delta as f64 * 100.0 / before as f64;
    format!("{value:+.1}%")
}

fn ratio(part: u64, whole: u64) -> f64 {
    if whole == 0 {
        return 0.0;
    }
    #[allow(clippy::cast_precision_loss, reason = "a display ratio")]
    let value = part as f64 * 100.0 / whole as f64;
    value
}

/// Text bytes split by where the code comes from. The four parts add up to
/// the text section.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
#[non_exhaustive]
pub struct Breakdown {
    /// Groups whose crate is one of the caller's own crates.
    pub own: u64,
    /// Every other crate, and symbols that are not Rust.
    pub dependencies: u64,
    /// `std`, `core` and `alloc`.
    pub standard: u64,
    pub unattributed: u64,
}

/// Splits the text section of `analysis` by where the code comes from.
/// `own_crates` are the caller's crates; `-` and `_` are the same in them.
#[must_use]
pub fn breakdown(analysis: &Analysis, own_crates: &[String]) -> Breakdown {
    let mut split = Breakdown {
        unattributed: analysis.unattributed_bytes(),
        ..Breakdown::default()
    };
    for group in &analysis.groups {
        let part = match class(&group.crate_name, own_crates) {
            "own" => &mut split.own,
            "std" => &mut split.standard,
            _ => &mut split.dependencies,
        };
        *part += group.bytes;
    }
    split
}

/// `std`, `own` or `other`: where a crate's code comes from. `-` and `_`
/// are the same in `own_crates` (a package name for its crate name).
pub(crate) fn class(crate_name: &str, own_crates: &[String]) -> &'static str {
    let own = |own: &String| {
        own.len() == crate_name.len()
            && own
                .bytes()
                .zip(crate_name.bytes())
                .all(|(a, b)| a == b || (a == b'-' && b == b'_'))
    };
    if crate_name == "std" {
        "std"
    } else if own_crates.iter().any(own) {
        "own"
    } else {
        "other"
    }
}

mod json;

pub use json::render_json;

#[cfg(test)]
mod tests;
