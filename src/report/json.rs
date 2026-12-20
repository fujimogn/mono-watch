//! The machine-readable report: `format` `mono-watch-report`, schema 1.

use super::{Agreement, Base, Condition, RenderOptions, agreement, class, known};
use crate::analysis::Analysis;
use crate::classify::breakdown;
use crate::compare::Comparison;
use crate::json::Out;
use crate::record::{Conditions, Record};

const SCHEMA: u64 = 1;

/// Renders the report of one executable as JSON (one line, ending in a
/// newline). Every group and every change is listed; `top` and
/// `top_increase` apply only to the text report. The keys are described in
/// `docs/reference.md`; within schema 1 keys are only ever added.
#[must_use]
pub fn render_json(head: &Record, base: Base<'_>, options: &RenderOptions) -> String {
    let analysis = &head.analysis;
    let comparison = base.comparison();
    let mut out = Out::with_capacity(512 + 128 * analysis.groups.len());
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
    out.finish()
}

fn write_target(out: &mut Out, head: &Record) {
    let analysis = &head.analysis;
    let conditions = &head.conditions;
    out.open("target", "{");
    out.text("name", &conditions.name);
    // An executable read without conditions (show, diff) has none of these.
    let has_conditions = known(conditions);
    out.nonempty_text("triple", &conditions.triple);
    out.nonempty_text("rustc", &conditions.rustc);
    if has_conditions {
        out.text("build_conditions", &conditions.build_conditions);
        out.text("build_key", &conditions.build_key());
    } else {
        out.null("build_conditions");
        out.null("build_key");
    }
    out.nonempty_text("commit", &head.commit);
    out.text("section", &analysis.section);
    out.optional_text(
        "size_source",
        analysis.size_source.map(|source| source.as_str()),
    );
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
    out.nonempty_text("commit", commit.unwrap_or_default());
    match base {
        Base::Found {
            path: Some(path), ..
        } => out.text("path", &path.display().to_string()),
        _ => out.null("path"),
    }
    out.optional_text("reason", reason.as_deref());
    match base {
        Base::Found { conditions, .. } => {
            let (word, fields) = match agreement(head_conditions, conditions) {
                Agreement::Same => ("same", Vec::new()),
                Agreement::Differ { fields, .. } => ("differ", fields),
                Agreement::Unknown => ("unknown", Vec::new()),
            };
            out.text("conditions", word);
            out.strings(
                "conditions_differ",
                fields.iter().map(|field| match field {
                    Condition::Triple => "triple",
                    Condition::Rustc => "rustc",
                    Condition::BuildConditions => "build_conditions",
                }),
            );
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
    out.strings("scope", options.scope.names());
    out.optional_text("regex", options.filter());
    out.number("shown", shown);
    out.number("total", total);
}
