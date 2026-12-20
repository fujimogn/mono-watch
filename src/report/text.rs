//! The human-readable report.

use std::borrow::Cow;
use std::fmt::Write as _;

use super::{Agreement, Base, Condition, Grouping, RenderOptions, agreement, class};
use crate::analysis::Analysis;
use crate::classify::{Scope, breakdown};
use crate::compare::{Comparison, signed};
use crate::record::{Conditions, Record};

/// The text, or `(empty)`.
fn or_empty(text: &str) -> &str {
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

const SIZE_NOTE: &str = "  note: sizes are st_size on ELF and the PDB procedure length on Windows (both cut at the next symbol), and the distance to the next symbol on Mach-O (approximate). Inlined copies are not counted; for more, see -Zprint-mono-items (nightly) or cargo llvm-lines.";

/// Renders the human report of one executable.
#[must_use]
pub fn render_text(head: &Record, base: Base<'_>, options: &RenderOptions) -> String {
    let own_given = !options.own_crates.is_empty();
    super::render_in_attribution_view(
        &head.analysis,
        base.comparison(),
        options,
        |analysis, comparison, options| {
            write_report(head, base, analysis, comparison, options, own_given)
        },
    )
}

fn write_report(
    head: &Record,
    base: Base<'_>,
    analysis: &Analysis,
    comparison: Option<&Comparison>,
    options: &RenderOptions,
    own_given: bool,
) -> String {
    let mut out = String::new();
    write_heading(&mut out, &head.conditions);
    if let Some(mode) = options.crate_attribution {
        let unknown = if mode == super::CrateAttribution::Trait {
            " (? = unknown)"
        } else {
            ""
        };
        let _ = writeln!(out, "  crate attribution: {}{unknown}", mode.as_str());
    }
    write_base(&mut out, head, base);
    write_totals(&mut out, analysis, base.text_before(), options, own_given);
    if !options.lists_all() {
        write_filter(&mut out, analysis, options);
    }
    if options.crate_attribution == Some(super::CrateAttribution::Trait) {
        if let Some(comparison) = comparison {
            write_increases::<true>(&mut out, comparison, options);
        }
        write_duplicates::<true>(&mut out, analysis, options);
    } else {
        if let Some(comparison) = comparison {
            write_increases::<false>(&mut out, comparison, options);
        }
        write_duplicates::<false>(&mut out, analysis, options);
    }
    let _ = writeln!(out, "{SIZE_NOTE}");
    out
}

fn write_heading(out: &mut String, conditions: &Conditions) {
    let _ = write!(out, "mono-watch: {}", visible_name(&conditions.name));
    match (conditions.triple.is_empty(), conditions.rustc.is_empty()) {
        (false, false) => {
            let _ = write!(
                out,
                " ({}, {})",
                conditions.triple,
                rustc_label(&conditions.rustc)
            );
        }
        (false, true) => {
            let _ = write!(out, " ({})", conditions.triple);
        }
        (true, false) => {
            let _ = write!(out, " ({})", rustc_label(&conditions.rustc));
        }
        (true, true) => {}
    }
}

fn write_base(out: &mut String, head: &Record, base: Base<'_>) {
    let conditions = &head.conditions;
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
        Base::Measured { base, path, .. } if base.record.commit.is_empty() => {
            format!(
                "base {}",
                path.map_or_else(
                    || base.record.conditions.name.clone(),
                    |path| path.display().to_string()
                )
            )
        }
        Base::Measured { base, .. } => format!("base {}", short(&base.record.commit)),
    };
    let _ = writeln!(out, "\n  {base_text}");
    if let Base::Measured { base, source, .. } = base {
        let _ = writeln!(out, "  base source: {}", source.as_str());
        let rules = base.grouping;
        if rules != Grouping::Same {
            let _ = writeln!(
                out,
                "  grouping rules: {}; per-function changes omitted. Re-record both executables with the same mono-watch version to compare groups.",
                rules.as_str()
            );
        }
    }
    if matches!(base, Base::Found { .. } | Base::Measured { .. }) {
        match agreement(conditions, base.conditions()) {
            Agreement::Same => {}
            Agreement::Unknown => {
                let _ = writeln!(out, "  conditions: not known (an executable records none)");
            }
            Agreement::Differ {
                base: old_conditions,
                fields,
            } => {
                let parts: Vec<String> = fields
                    .iter()
                    .map(|field| match field {
                        Condition::Triple => {
                            format!("triple {} -> {}", old_conditions.triple, conditions.triple)
                        }
                        Condition::Rustc => {
                            format!(
                                "{} -> {}",
                                rustc_label(&old_conditions.rustc),
                                rustc_label(&conditions.rustc)
                            )
                        }
                        Condition::BuildConditions => format!(
                            "build conditions {} -> {}",
                            or_empty(&old_conditions.build_conditions),
                            or_empty(&conditions.build_conditions)
                        ),
                    })
                    .collect();
                let _ = writeln!(out, "  conditions differ: {}", parts.join(", "));
            }
        }
    }
}

fn write_totals(
    out: &mut String,
    analysis: &Analysis,
    text_before: Option<u64>,
    options: &RenderOptions,
    own_given: bool,
) {
    let delta = text_before.map_or(String::new(), |before| {
        let delta = signed(analysis.text_bytes) - signed(before);
        format!(" ({} B, {})", signed_bytes(delta), percent(delta, before))
    });
    let _ = writeln!(
        out,
        "  {} {} B{delta}  file {} B  in functions {:.1}%",
        analysis.section,
        bytes(analysis.text_bytes),
        bytes(analysis.file_bytes),
        ratio(analysis.counted_bytes, analysis.text_bytes)
    );
    let split = breakdown(analysis, &options.own_crates, &options.std_crates);
    let own = if !own_given {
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
}

fn is_listed(options: &RenderOptions, key: &str, crate_name: &str) -> bool {
    options.lists_all() || options.shows(key, class(crate_name, options))
}

fn write_filter(out: &mut String, analysis: &Analysis, options: &RenderOptions) {
    let listed = analysis
        .groups
        .iter()
        .filter(|g| is_listed(options, &g.key, &g.crate_name))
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
        analysis.groups.len()
    );
}

fn write_increases<const SHOW_CRATE: bool>(
    out: &mut String,
    comparison: &Comparison,
    options: &RenderOptions,
) {
    let top_increase = options.top_increase;
    let changes: Vec<_> = comparison
        .changes
        .iter()
        .filter(|x| {
            options.lists_all() || is_listed(options, &x.key, x.crate_name().unwrap_or("?"))
        })
        .collect();
    let mut ownership = changes.iter().filter_map(|change| {
        let before = change.before_crate()?;
        let after = change.after_crate()?;
        (before != after).then_some((change, before, after))
    });
    for (change, before, after) in ownership.by_ref().take(rows(top_increase)) {
        let _ = writeln!(
            out,
            "  crate changed: {} ({} -> {})",
            visible_name(&change.key),
            visible_name(before),
            visible_name(after)
        );
    }
    let omitted = ownership.count();
    if omitted > 0 {
        let _ = writeln!(out, "  {omitted} more crate changes omitted");
    }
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
        let _ = write!(
            out,
            "    {:>BYTES_COLUMN$} B  {:>CHANGE_PERCENT_COLUMN$}  {}  copies {}→{}{mark}",
            signed_bytes(change.delta()),
            percent(change.delta(), change.before_bytes),
            visible_name(&change.key),
            change.before_copies,
            change.after_copies
        );
        if SHOW_CRATE {
            let _ = write!(
                out,
                "  [crate: {}]",
                visible_name(change.crate_name().unwrap_or("?"))
            );
        }
        out.push('\n');
    }
    let removed = changes.iter().filter(|x| x.after_copies == 0).count();
    if removed > 0 {
        let _ = writeln!(out, "    [DEL] functions removed: {removed}");
    }
    let _ = writeln!(
        out,
        "    {:>BYTES_COLUMN$} B  {:CHANGE_PERCENT_COLUMN$}  [inlined or unattributed]",
        signed_bytes(comparison.unattributed_delta),
        ""
    );
}

fn write_duplicates<const SHOW_CRATE: bool>(
    out: &mut String,
    analysis: &Analysis,
    options: &RenderOptions,
) {
    let top = options.top;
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
    let duplicated = analysis
        .groups
        .iter()
        .filter(|g| g.copies > 1 && is_listed(options, &g.key, &g.crate_name));
    for group in duplicated.take(rows(top)) {
        let _ = write!(
            out,
            "    {:>BYTES_COLUMN$}  {:>COPIES_COLUMN$}  {:>SHARE_NUMBER_COLUMN$.1}%  {}",
            bytes(group.bytes),
            group.copies,
            ratio(group.bytes, analysis.text_bytes),
            visible_name(&group.key)
        );
        if SHOW_CRATE {
            let _ = write!(out, "  [crate: {}]", visible_name(&group.crate_name));
        }
        out.push('\n');
    }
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
