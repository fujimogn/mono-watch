//! The human report: one table per executable.

use std::fmt::Write as _;

use crate::compare::Comparison;
use crate::read::Analysis;
use crate::record::Record;

/// What is known about the base commit's record.
#[derive(Clone, Copy, Debug)]
#[non_exhaustive]
pub enum Baseline<'a> {
    /// The caller found no merge-base commit.
    NoMergeBase,
    /// No record of the commit under the same conditions.
    Missing { commit: &'a str },
    /// A record exists but cannot be used (broken file, other schema).
    Unreadable { commit: &'a str, reason: &'a str },
    Found {
        commit: &'a str,
        comparison: &'a Comparison,
    },
}

impl Baseline<'_> {
    fn comparison(&self) -> Option<&Comparison> {
        match self {
            Self::Found { comparison, .. } => Some(comparison),
            _ => None,
        }
    }
}

/// Renders the human report of one executable.
#[must_use]
pub fn render(
    head: &Record,
    baseline: Baseline<'_>,
    top: usize,
    top_increase: usize,
    own_crates: &[String],
) -> String {
    let a = &head.analysis;
    let mut out = String::new();
    let comparison = baseline.comparison();
    let base_text = match baseline {
        Baseline::Found { commit, .. } => format!("base {} (merge-base)", short(commit)),
        Baseline::Missing { commit } => {
            format!("no base (no record for merge-base {})", short(commit))
        }
        Baseline::Unreadable { commit, reason } => {
            format!(
                "no base (record for merge-base {} is unreadable: {reason})",
                short(commit)
            )
        }
        Baseline::NoMergeBase => "no base (no merge-base)".to_owned(),
    };
    let _ = writeln!(
        out,
        "mono-watch: {} ({}, rustc {})  {base_text}",
        head.name, head.triple, head.rustc
    );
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
    let split = breakdown(a, own_crates);
    let own = if own_crates.is_empty() {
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
        let _ = writeln!(out, "  top increases {top_increase}");
        let increases: Vec<_> = c
            .changes
            .iter()
            .filter(|x| x.delta() > 0)
            .take(top_increase)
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
    let _ = writeln!(out, "  top {top} duplicated (2+ copies, by total size)");
    let _ = writeln!(
        out,
        "    {:>10}  {:>6}  {:>6}  name",
        "total B", "copies", "share"
    );
    for group in a.groups.iter().filter(|g| g.copies > 1).take(top) {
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

fn short(sha: &str) -> &str {
    sha.get(..9).unwrap_or(sha)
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
pub struct Breakdown {
    /// Groups whose crate is one of the caller's own crates.
    pub own: u64,
    /// Every other crate, and symbols that are not Rust.
    pub dependencies: u64,
    /// `std`, `core` and `alloc`.
    pub standard: u64,
    pub unattributed: u64,
}

#[must_use]
pub fn breakdown(analysis: &Analysis, own_crates: &[String]) -> Breakdown {
    let mut split = Breakdown {
        unattributed: analysis.unattributed_bytes(),
        ..Breakdown::default()
    };
    for group in &analysis.groups {
        if group.krate == "std" {
            split.standard += group.bytes;
        } else if own_crates.contains(&group.krate) {
            split.own += group.bytes;
        } else {
            split.dependencies += group.bytes;
        }
    }
    split
}

#[cfg(test)]
mod tests;
