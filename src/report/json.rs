//! The machine-readable report: `format` `mono-watch-report`, schema 2.

use super::{Agreement, Base, Condition, RenderOptions, agreement, class, known};
use crate::analysis::Analysis;
use crate::classify::breakdown;
use crate::compare::{Comparison, signed};
use crate::json::Out;
use crate::read::DetectedRustc;
use crate::record::Record;

const SCHEMA: u64 = 2;

/// Renders the report of one executable as JSON (one line, ending in a
/// newline). Every group and every change is listed; `top` and
/// `top_increase` apply only to the text report. The keys are described in
/// `docs/reference.md`; within schema 2 keys are only ever added.
#[must_use]
pub fn render_json(head: &Record, base: Base<'_>, options: &RenderOptions) -> String {
    render_json_with_compiler(head, base, options, None)
}

/// Same as [`render_json`], with an optional compiler observation for the
/// target. It does not take the place of the record's build conditions.
#[must_use]
pub fn render_json_with_compiler(
    head: &Record,
    base: Base<'_>,
    options: &RenderOptions,
    compiler: Option<&DetectedRustc>,
) -> String {
    let own_given = !options.own_crates.is_empty();
    super::render_in_attribution_view(
        &head.analysis,
        base.comparison(),
        options,
        |analysis, comparison, options| {
            write_report(
                head, base, analysis, comparison, options, own_given, compiler,
            )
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
    compiler: Option<&DetectedRustc>,
) -> String {
    let mut out = Out::with_capacity(512 + 128 * analysis.groups.len());
    out.raw("{");
    out.text("format", "mono-watch-report");
    out.number("schema", SCHEMA);
    if let Some(mode) = options.crate_attribution {
        out.text("crate_attribution", mode.as_str());
    }

    write_target(&mut out, head, compiler);
    write_breakdown(&mut out, analysis, options, own_given);
    write_base(&mut out, head, base, comparison);
    write_changes(&mut out, comparison, options);
    let shown = write_groups(&mut out, analysis, options);
    write_filter(&mut out, options, shown, analysis.groups.len());
    out.raw("}}\n");
    out.finish()
}

fn write_target(out: &mut Out, head: &Record, compiler: Option<&DetectedRustc>) {
    let analysis = &head.analysis;
    let conditions = &head.conditions;
    out.open("target", "{");
    out.text("name", &conditions.name);
    // An executable read without conditions (show, diff) has none of these.
    let has_conditions = known(conditions);
    out.nonempty_text("triple", &conditions.triple);
    out.nonempty_text("rustc", &conditions.rustc);
    if let Some(compiler) = compiler {
        out.open("detected_rustc", "{");
        out.text("version", compiler.version());
        out.text("source", compiler.source());
        out.raw("}");
    }
    if has_conditions {
        out.text("build_conditions", &conditions.build_conditions);
        out.text("build_key", &conditions.build_key());
    } else {
        out.null("build_conditions");
        out.null("build_key");
    }
    out.nonempty_text("commit", &head.commit);
    write_rules(out, head);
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

fn write_breakdown(out: &mut Out, analysis: &Analysis, options: &RenderOptions, own_given: bool) {
    let split = breakdown(analysis, &options.own_crates, &options.std_crates);
    out.open("breakdown", "{");
    out.number("own", split.own);
    out.number("std", split.std);
    out.number("other", split.other);
    out.number("unattributed", split.unattributed);
    out.boolean("own_given", own_given);
    out.raw("}");
}

fn write_rules(out: &mut Out, record: &Record) {
    if let Some(rules) = record.grouping_rules() {
        out.number("grouping_rules", rules);
    } else {
        out.null("grouping_rules");
    }
}

fn write_base(out: &mut Out, head: &Record, base: Base<'_>, comparison: Option<&Comparison>) {
    out.open("base", "{");
    let (status, commit, path, reason) = match base {
        Base::NotGiven => ("none", None, None, None),
        Base::Missing { commit } => ("missing", Some(commit), None, None),
        Base::Unreadable { commit, error } => {
            ("unreadable", Some(commit), None, Some(error.report()))
        }
        Base::Found { commit, path, .. } => ("found", Some(commit), path, None),
        Base::Measured { base, path, .. } => {
            ("found", Some(base.record.commit.as_str()), path, None)
        }
    };
    out.text("status", status);
    out.nonempty_text("commit", commit.unwrap_or_default());
    out.optional_text(
        "path",
        path.map(|path| path.display().to_string()).as_deref(),
    );
    out.optional_text("reason", reason.as_deref());

    if let Base::Measured { base, source, .. } = base {
        out.text("source", source.as_str());
        out.text("grouping", base.grouping.as_str());
        write_rules(out, base.record);
    } else {
        out.optional_text("source", (status == "found").then_some("unknown"));
        out.optional_text("grouping", (status == "found").then_some("unknown"));
        out.null("grouping_rules");
    }

    if status == "found" {
        let (word, fields) = match agreement(&head.conditions, base.conditions()) {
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
    } else {
        out.null("conditions");
        out.null("conditions_differ");
    }
    if let Some(bytes) = base.text_before() {
        out.number("text_bytes", bytes);
        out.number(
            "text_delta",
            signed(head.analysis.text_bytes) - signed(bytes),
        );
    } else {
        out.null("text_bytes");
        out.null("text_delta");
    }
    if let Some(comparison) = comparison {
        out.number("unattributed_delta", comparison.unattributed_delta);
    } else {
        out.null("unattributed_delta");
    }
    out.raw("}");
}

fn write_changes(out: &mut Out, comparison: Option<&Comparison>, options: &RenderOptions) {
    match comparison {
        Some(cmp) => {
            out.open("changes", "[");
            for change in &cmp.changes {
                let crate_name = change.crate_name().unwrap_or("?");
                let class = class(crate_name, options);
                if !options.shows(&change.key, class) {
                    continue;
                }
                out.element();
                out.text("key", &change.key);
                out.text("crate", crate_name);
                out.optional_text("before_crate", change.before_crate());
                out.optional_text("after_crate", change.after_crate());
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
