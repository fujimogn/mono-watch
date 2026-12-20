//! The machine-readable report: `format` `mono-watch-report`, schema 1.

use std::io::Write as _;

use super::{Agreement, Base, Condition, RenderOptions, agreement, breakdown, class, known};
use crate::compare::Comparison;
use crate::read::Analysis;
use crate::record::{Conditions, Record};

const SCHEMA: u64 = 1;

/// Writes JSON values into one buffer, with `serde_json`'s escaping for
/// strings, in a fixed key order.
struct Out(Vec<u8>);

impl Out {
    fn raw(&mut self, text: &str) {
        self.0.extend_from_slice(text.as_bytes());
    }

    fn key(&mut self, key: &str) {
        if !matches!(self.0.last(), Some(b'{' | b'[')) {
            self.0.push(b',');
        }
        self.string(key);
        self.0.push(b':');
    }

    fn string(&mut self, value: &str) {
        serde_json::to_writer(&mut self.0, value).expect("a string always serializes");
    }

    fn text(&mut self, key: &str, value: &str) {
        self.key(key);
        self.string(value);
    }

    /// A string, or `null` when it is empty (not known).
    fn known(&mut self, key: &str, value: &str) {
        if value.is_empty() {
            self.null(key);
        } else {
            self.text(key, value);
        }
    }

    fn number(&mut self, key: &str, value: impl std::fmt::Display) {
        self.key(key);
        let _ = write!(self.0, "{value}");
    }

    fn null(&mut self, key: &str) {
        self.key(key);
        self.raw("null");
    }

    fn boolean(&mut self, key: &str, value: bool) {
        self.key(key);
        self.raw(if value { "true" } else { "false" });
    }

    fn open(&mut self, key: &str, bracket: &str) {
        self.key(key);
        self.raw(bracket);
    }

    fn element(&mut self) {
        if !matches!(self.0.last(), Some(b'[')) {
            self.0.push(b',');
        }
        self.0.push(b'{');
    }
}

/// Renders the report of one executable as JSON (one line, ending in a
/// newline). Every group and every change is listed; `top` and
/// `top_increase` apply only to the text report. The keys are described in
/// `docs/reference.md`; within schema 1 keys are only ever added.
#[must_use]
pub fn render_json(head: &Record, base: Base<'_>, options: &RenderOptions) -> String {
    let analysis = &head.analysis;
    let comparison = base.comparison();
    let mut out = Out(Vec::with_capacity(512 + 128 * analysis.groups.len()));
    out.raw("{");
    out.text("format", "mono-watch-report");
    out.number("schema", SCHEMA);

    write_target(&mut out, head);
    write_breakdown(&mut out, analysis, options);
    write_base(&mut out, &head.conditions, base, comparison);
    write_changes(&mut out, comparison, options);
    let shown = write_groups(&mut out, analysis, options);
    write_filter(&mut out, options, shown, analysis.groups.len());
    out.raw("}}\n");
    String::from_utf8(out.0).expect("JSON written from strings is UTF-8")
}

fn write_target(out: &mut Out, head: &Record) {
    let analysis = &head.analysis;
    let conditions = &head.conditions;
    out.open("target", "{");
    out.text("name", &conditions.name);
    // An executable read without conditions (show, diff) has none of these.
    let has_conditions = known(conditions);
    out.known("triple", &conditions.triple);
    out.known("rustc", &conditions.rustc);
    if has_conditions {
        out.text("build_conditions", &conditions.build_conditions);
        out.text("build_key", &conditions.build_key());
    } else {
        out.null("build_conditions");
        out.null("build_key");
    }
    out.known("commit", &head.commit);
    out.text("section", &analysis.section);
    match analysis.size_source {
        Some(source) => out.text("size_source", source.as_str()),
        None => out.null("size_source"),
    }
    out.number("text_bytes", analysis.text_bytes);
    out.number("file_bytes", analysis.file_bytes);
    out.number("counted_bytes", analysis.counted_bytes);
    out.raw("}");
}

fn write_breakdown(out: &mut Out, analysis: &Analysis, options: &RenderOptions) {
    let split = breakdown(analysis, &options.own_crates, &options.std_crates);
    out.open("breakdown", "{");
    out.number("own", split.own);
    out.number("std", split.std);
    out.number("other", split.other);
    out.number("unattributed", split.unattributed);
    out.boolean("own_given", !options.own_crates.is_empty());
    out.raw("}");
}

fn write_base(
    out: &mut Out,
    head_conditions: &Conditions,
    base: Base<'_>,
    comparison: Option<&Comparison>,
) {
    out.open("base", "{");
    let (status, commit, reason) = match base {
        Base::NotGiven => ("none", None, None),
        Base::Missing { commit } => ("missing", Some(commit), None),
        Base::Unreadable { commit, error } => ("unreadable", Some(commit), Some(error.report())),
        Base::Found { commit, .. } => ("found", Some(commit), None),
    };
    out.text("status", status);
    match commit {
        Some(commit) => out.known("commit", commit),
        None => out.null("commit"),
    }
    match base {
        Base::Found {
            path: Some(path), ..
        } => out.text("path", &path.display().to_string()),
        _ => out.null("path"),
    }
    match &reason {
        Some(reason) => out.text("reason", reason),
        None => out.null("reason"),
    }
    match base {
        Base::Found { conditions, .. } => {
            let (word, fields) = match agreement(head_conditions, conditions) {
                Agreement::Same => ("same", Vec::new()),
                Agreement::Differ { fields, .. } => ("differ", fields),
                Agreement::Unknown => ("unknown", Vec::new()),
            };
            out.text("conditions", word);
            out.open("conditions_differ", "[");
            for (i, field) in fields.iter().enumerate() {
                if i > 0 {
                    out.raw(",");
                }
                out.string(match field {
                    Condition::Triple => "triple",
                    Condition::Rustc => "rustc",
                    Condition::BuildConditions => "build_conditions",
                });
            }
            out.raw("]");
        }
        _ => {
            out.null("conditions");
            out.null("conditions_differ");
        }
    }
    match comparison {
        Some(cmp) => {
            out.number("text_bytes", cmp.text_before);
            out.number("text_delta", cmp.text_delta());
            out.number("unattributed_delta", cmp.unattributed_delta);
        }
        None => {
            out.null("text_bytes");
            out.null("text_delta");
            out.null("unattributed_delta");
        }
    }
    out.raw("}");
}

fn write_changes(out: &mut Out, comparison: Option<&Comparison>, options: &RenderOptions) {
    match comparison {
        Some(cmp) => {
            out.open("changes", "[");
            for change in &cmp.changes {
                let crate_name = crate::group::crate_of(&change.key);
                let class = class(&crate_name, options);
                if !options.shows(&change.key, class) {
                    continue;
                }
                out.element();
                out.text("key", &change.key);
                out.text("crate", &crate_name);
                out.text("class", class.as_str());
                out.text("status", change.status().as_str());
                out.number("before_copies", change.before_copies);
                out.number("after_copies", change.after_copies);
                out.number("before_bytes", change.before_bytes);
                out.number("after_bytes", change.after_bytes);
                out.number("delta", change.delta());
                out.raw("}");
            }
            out.raw("]");
        }
        None => out.null("changes"),
    }
}

fn write_groups(out: &mut Out, analysis: &Analysis, options: &RenderOptions) -> usize {
    out.open("groups", "[");
    let mut shown = 0usize;
    for group in &analysis.groups {
        let class = class(&group.crate_name, options);
        if !options.shows(&group.key, class) {
            continue;
        }
        shown += 1;
        out.element();
        out.text("key", &group.key);
        out.text("crate", &group.crate_name);
        out.text("class", class.as_str());
        out.number("copies", group.copies);
        out.number("bytes", group.bytes);
        out.raw("}");
    }
    out.raw("]");
    shown
}

fn write_filter(out: &mut Out, options: &RenderOptions, shown: usize, total: usize) {
    out.open("filter", "{");
    out.open("scope", "[");
    for (i, name) in options.scope.names().iter().enumerate() {
        if i > 0 {
            out.raw(",");
        }
        out.string(name);
    }
    out.raw("]");
    match options.filter() {
        Some(pattern) => out.text("regex", pattern),
        None => out.null("regex"),
    }
    out.number("shown", shown);
    out.number("total", total);
}
