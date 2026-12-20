//! The human-readable report.

use std::borrow::Cow;
use std::fmt::Write as _;

use super::{Agreement, Base, RenderOptions, Scope, agreement, breakdown, class};
use crate::record::Record;

/// The text, or `(empty)`.
fn shown(text: &str) -> &str {
    if text.is_empty() { "(empty)" } else { text }
}

/// `rustc <version>`, without doubling `rustc` when the value is the whole
/// `rustc -V` line.
fn rustc_label(value: &str) -> String {
    if value.starts_with("rustc ") {
        value.to_owned()
    } else {
        format!("rustc {value}")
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

fn visible_name(name: &str) -> Cow<'_, str> {
    if !name.chars().any(char::is_control) {
        return Cow::Borrowed(name);
    }
    let mut escaped = String::with_capacity(name.len());
    for ch in name.chars() {
        if ch.is_control() {
            escaped.extend(ch.escape_debug());
        } else {
            escaped.push(ch);
        }
    }
    Cow::Owned(escaped)
}

const BYTES_COLUMN: usize = 10;
const CHANGE_PERCENT_COLUMN: usize = 7;
const COPIES_COLUMN: usize = 6;
const SHARE_COLUMN: usize = 6;
const SHARE_NUMBER_COLUMN: usize = SHARE_COLUMN - 1;
const SHORT_COMMIT_LENGTH: usize = 9;

/// Renders the human report of one executable.
#[must_use]
pub fn render_text(head: &Record, base: Base<'_>, options: &RenderOptions) -> String {
    let (top, top_increase) = (options.top, options.top_increase);
    let a = &head.analysis;
    let mut out = String::new();
    let comparison = base.comparison();
    let base_text = match base {
        Base::Found {
            commit: "",
            path: Some(path),
            ..
        } => format!("base {}", path.display()),
        Base::Found { commit, .. } => format!("base {}", short(commit)),
        Base::Missing { commit } => format!("base: missing ({})", short(commit)),
        Base::Unreadable { commit, error } => {
            format!("base: unreadable ({}): {}", short(commit), error.report())
        }
        Base::NotGiven => "base: none".to_owned(),
    };
    let c = &head.conditions;
    let _ = write!(out, "mono-watch: {}", visible_name(&c.name));
    match (c.triple.is_empty(), c.rustc.is_empty()) {
        (false, false) => {
            let _ = write!(out, " ({}, {})", c.triple, rustc_label(&c.rustc));
        }
        (false, true) => {
            let _ = write!(out, " ({})", c.triple);
        }
        (true, false) => {
            let _ = write!(out, " ({})", rustc_label(&c.rustc));
        }
        (true, true) => {}
    }
    let _ = writeln!(out, "\n  {base_text}");
    if let Base::Found { conditions, .. } = base {
        match agreement(c, conditions) {
            Agreement::Same => {}
            Agreement::Unknown => {
                let _ = writeln!(out, "  conditions: not known (an executable records none)");
            }
            Agreement::Differ(names) => {
                let base = conditions.expect("known conditions");
                let parts: Vec<String> = names
                    .iter()
                    .map(|&name| match name {
                        "triple" => format!("triple {} -> {}", base.triple, c.triple),
                        "rustc" => {
                            format!("{} -> {}", rustc_label(&base.rustc), rustc_label(&c.rustc))
                        }
                        _ => format!(
                            "build conditions {} -> {}",
                            shown(&base.build_conditions),
                            shown(&c.build_conditions)
                        ),
                    })
                    .collect();
                let _ = writeln!(out, "  conditions differ: {}", parts.join(", "));
            }
        }
    }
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
    let split = breakdown(a, &options.own_crates, &options.std_crates);
    let own = if options.own_crates.is_empty() {
        "own (not given, counted as other)".to_owned()
    } else {
        format!("own {} B", bytes(split.own))
    };
    let _ = writeln!(
        out,
        "  breakdown: {own}  other {} B  std {} B  unattributed {} B",
        bytes(split.other),
        bytes(split.std),
        bytes(split.unattributed)
    );
    let shown = |key: &str, crate_name: &str| {
        options.lists_all() || options.shows(key, class(crate_name, options))
    };
    if !options.lists_all() {
        let listed = a
            .groups
            .iter()
            .filter(|g| shown(&g.key, &g.crate_name))
            .count();
        let mut how = String::new();
        if options.scope != Scope::default() {
            let _ = write!(how, " --scope {}", options.scope.names().join(","));
        }
        if let Some(pattern) = options.filter() {
            // Quoted for a POSIX shell, so the line can be pasted back.
            let _ = write!(how, " --filter '{}'", pattern.replace('\'', "'\\''"));
        }
        let _ = writeln!(
            out,
            "  filtered:{how}  ({listed} of {} groups)",
            a.groups.len()
        );
    }
    if let Some(c) = comparison {
        // A change has no crate of its own; its key gives it.
        let changes: Vec<_> = c
            .changes
            .iter()
            .filter(|x| options.lists_all() || shown(&x.key, &crate::group::crate_of(&x.key)))
            .collect();
        let _ = writeln!(out, "  {} increases", count_label(top_increase));
        let increases: Vec<_> = changes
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
                "    {:>BYTES_COLUMN$} B  {:>CHANGE_PERCENT_COLUMN$}  {}  copies {}→{}{mark}",
                signed_bytes(change.delta()),
                percent(change.delta(), change.before_bytes),
                visible_name(&change.key),
                change.before_copies,
                change.after_copies
            );
        }
        let removed = changes.iter().filter(|x| x.after_copies == 0).count();
        if removed > 0 {
            let _ = writeln!(out, "    [DEL] functions removed: {removed}");
        }
        let _ = writeln!(
            out,
            "    {:>BYTES_COLUMN$} B  {:CHANGE_PERCENT_COLUMN$}  [inlined or unattributed]",
            signed_bytes(c.unattributed_delta),
            ""
        );
    }
    let _ = writeln!(
        out,
        "  {} duplicated (2+ copies, by total size)",
        count_label(top)
    );
    let _ = writeln!(
        out,
        "    {:>BYTES_COLUMN$}  {:>COPIES_COLUMN$}  {:>SHARE_COLUMN$}  name",
        "total B", "copies", "share"
    );
    let duplicated = a
        .groups
        .iter()
        .filter(|g| g.copies > 1 && shown(&g.key, &g.crate_name));
    for group in duplicated.take(rows(top)) {
        let _ = writeln!(
            out,
            "    {:>BYTES_COLUMN$}  {:>COPIES_COLUMN$}  {:>SHARE_NUMBER_COLUMN$.1}%  {}",
            bytes(group.bytes),
            group.copies,
            ratio(group.bytes, a.text_bytes),
            visible_name(&group.key)
        );
    }
    const SIZE_NOTE: &str = "  note: sizes are st_size on ELF and the PDB procedure length on Windows (both cut at the next symbol), and the distance to the next symbol on Mach-O (approximate). Inlined copies are not counted; for more, see -Zprint-mono-items (nightly) or cargo llvm-lines.";
    let _ = writeln!(out, "{SIZE_NOTE}");
    out
}

/// The first 9 digits of a commit hash; any other label stays whole.
fn short(commit: &str) -> &str {
    let looks_like_hash =
        matches!(commit.len(), 40 | 64) || commit.bytes().any(|byte| byte.is_ascii_alphabetic());
    if commit.len() > SHORT_COMMIT_LENGTH
        && looks_like_hash
        && commit.bytes().all(|b| b.is_ascii_hexdigit())
    {
        &commit[..SHORT_COMMIT_LENGTH]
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
