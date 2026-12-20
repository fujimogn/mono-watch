use super::{Base, RenderOptions, breakdown, render_text};
use crate::compare::compare;
use crate::read::{Analysis, Group};
use crate::record::{Conditions, Record};

fn record(conditions: &str, text: u64, groups: &[(&str, u64, u64)]) -> Record {
    let groups: Vec<Group> = groups
        .iter()
        .map(|&(key, copies, bytes)| Group {
            key: key.to_owned(),
            crate_name: "a".to_owned(),
            copies,
            bytes,
        })
        .collect();
    Record::new(
        Conditions::new("app", "aarch64-apple-darwin", "1.100.1", conditions),
        "0123456789abcdef",
        Analysis {
            section: "__text".to_owned(),
            size_source: None,
            text_bytes: text,
            file_bytes: text * 2,
            counted_bytes: groups.iter().map(|g| g.bytes).sum(),
            groups,
        },
    )
}

#[test]
fn report_shows_increases_unattributed_and_copies() {
    let base = record("c", 1_000, &[("a::f", 2, 600), ("a::gone", 1, 50)]);
    let head = record("c", 1_200, &[("a::f", 3, 900), ("a::new", 1, 40)]);
    let comparison = compare(&base.analysis, &head.analysis);
    let text = render_text(
        &head,
        Base::Found {
            commit: "feedfacecafe",
            path: None,
            comparison: &comparison,
            conditions: Some(&head.conditions),
        },
        &options(&["a".to_owned()]),
    );
    assert!(text.contains("  base feedfacec\n"), "{text}");
    assert!(text.contains("__text 1,200 B (+200 B, +20.0%)"), "{text}");
    assert!(text.contains("+300 B"), "{text}");
    assert!(text.contains("a::new  copies 0→1  [NEW]"), "{text}");
    assert!(text.contains("[DEL] functions removed: 1"), "{text}");
    assert!(
        text.contains("-90 B           [inlined or unattributed]"),
        "{text}"
    );
    assert!(text.contains("a::f\n"), "{text}");
    assert!(
        !text.contains("a::new\n"),
        "single copies are not listed: {text}"
    );
}

#[test]
fn report_without_base_shows_absolute_values_only() {
    let head = record("c", 1_200, &[("a::f", 3, 900)]);
    let text = render_text(
        &head,
        Base::Missing {
            commit: "feedfacecafe",
        },
        &options(&[]),
    );
    assert!(text.contains("  base: missing (feedfacec)\n"), "{text}");
    assert!(!text.contains("top increases"), "{text}");
}

#[test]
fn breakdown_splits_own_other_and_std_and_adds_up() {
    let mut head = record(
        "c",
        1_000,
        &[("mine::f", 2, 300), ("dep::g", 1, 200), ("core::h", 3, 100)],
    );
    for group in &mut head.analysis.groups {
        group.crate_name = crate::group::crate_of(&group.key);
    }
    let split = breakdown(&head.analysis, &["mine".to_owned()], &[]);
    assert_eq!(
        (split.own, split.other, split.std, split.unattributed),
        (300, 200, 100, 400)
    );
    assert_eq!(
        split.own + split.other + split.std + split.unattributed,
        1_000
    );
    let text = render_text(&head, Base::NotGiven, &options(&["mine".to_owned()]));
    assert!(
        text.contains("breakdown: own 300 B  other 200 B  std 100 B  unattributed 400 B"),
        "{text}"
    );
    let unknown = render_text(&head, Base::NotGiven, &options(&[]));
    assert!(
        unknown.contains("own (not given, counted as other)  other 500 B"),
        "{unknown}"
    );
}

#[test]
fn report_names_why_the_base_is_unusable() {
    let head = record("c", 1_200, &[("a::f", 3, 900)]);
    let text = render_text(
        &head,
        Base::Unreadable {
            commit: "feedfacecafe",
            error: &crate::Error::new(crate::ErrorKind::Record, "record schema is not 1"),
        },
        &options(&[]),
    );
    assert!(
        text.contains("  base: unreadable (feedfacec): record schema is not 1\n"),
        "{text}"
    );
    let none = render_text(&head, Base::NotGiven, &options(&[]));
    assert!(none.contains("  base: none\n"), "{none}");
}

fn options(own: &[String]) -> RenderOptions {
    RenderOptions {
        own_crates: own.to_vec(),
        ..RenderOptions::default()
    }
}

#[test]
fn zero_rows_means_every_row() {
    let base = record("c", 10_000, &[]);
    let groups: Vec<(String, u64, u64)> =
        (0..30).map(|i| (format!("a::f{i:02}"), 2, 100)).collect();
    let refs: Vec<(&str, u64, u64)> = groups
        .iter()
        .map(|(k, c, b)| (k.as_str(), *c, *b))
        .collect();
    let head = record("c", 10_000, &refs);
    let comparison = compare(&base.analysis, &head.analysis);
    let found = Base::Found {
        commit: "feedfacecafe",
        path: None,
        comparison: &comparison,
        conditions: Some(&head.conditions),
    };
    let rows = |text: &str| text.lines().filter(|l| l.contains("a::f")).count();
    let default = render_text(&head, found, &RenderOptions::default());
    assert_eq!(rows(&default), 20 + 5, "{default}");
    assert!(default.contains("  top 20 duplicated"), "{default}");
    assert!(default.contains("  top 5 increases"), "{default}");
    let all = RenderOptions {
        top: 0,
        top_increase: 0,
        ..RenderOptions::default()
    };
    let text = render_text(&head, found, &all);
    assert_eq!(rows(&text), 30 + 30, "{text}");
    assert!(text.contains("  all duplicated"), "{text}");
    assert!(text.contains("  all increases"), "{text}");
}

#[test]
fn render_options_default_to_the_command_line_defaults() {
    let options = RenderOptions::default();
    assert_eq!((options.top, options.top_increase), (20, 5));
    assert!(options.own_crates.is_empty());
}

/// The base is whatever record the caller passes; the report does not call
/// it the merge-base.
#[test]
fn the_report_never_calls_the_base_the_merge_base() {
    let head = record("c", 1_200, &[("a::f", 3, 900)]);
    let comparison = compare(&head.analysis, &head.analysis);
    let error = crate::Error::new(crate::ErrorKind::Record, "broken");
    for base in [
        Base::NotGiven,
        Base::Missing {
            commit: "feedfacecafe",
        },
        Base::Unreadable {
            commit: "feedfacecafe",
            error: &error,
        },
        Base::Found {
            commit: "feedfacecafe",
            path: None,
            comparison: &comparison,
            conditions: Some(&head.conditions),
        },
    ] {
        let text = render_text(&head, base, &RenderOptions::default());
        assert!(!text.contains("merge-base"), "{text}");
    }
}

fn json(head: &Record, base: Base<'_>, options: &RenderOptions) -> serde_json::Value {
    let text = super::render_json(head, base, options);
    assert!(text.ends_with("}\n") && text.lines().count() == 1, "{text}");
    serde_json::from_str(&text).expect("valid JSON")
}

/// "No change" and "nothing to compare with" are different in the JSON: the
/// first is `found` with no change, the second any other status and no
/// changes at all.
#[test]
fn json_tells_no_change_from_not_comparable() {
    let head = record("c", 1_200, &[("a::f", 3, 900)]);
    let same = compare(&head.analysis, &head.analysis);
    let found = json(
        &head,
        Base::Found {
            commit: "feedfacecafe",
            path: None,
            comparison: &same,
            conditions: Some(&head.conditions),
        },
        &RenderOptions::default(),
    );
    assert_eq!(found["base"]["status"], "found");
    assert_eq!(found["changes"], serde_json::json!([]));
    assert_eq!(found["base"]["text_delta"], 0);
    let error = crate::Error::new(crate::ErrorKind::Record, "record schema is not 1");
    for (base, status) in [
        (Base::NotGiven, "none"),
        (
            Base::Missing {
                commit: "feedfacecafe",
            },
            "missing",
        ),
        (
            Base::Unreadable {
                commit: "feedfacecafe",
                error: &error,
            },
            "unreadable",
        ),
    ] {
        let value = json(&head, base, &RenderOptions::default());
        assert_eq!(value["base"]["status"], status);
        assert!(value["changes"].is_null(), "{value}");
        assert!(value["base"]["text_delta"].is_null(), "{value}");
    }
    let unreadable = json(
        &head,
        Base::Unreadable {
            commit: "feedfacecafe",
            error: &error,
        },
        &RenderOptions::default(),
    );
    assert_eq!(unreadable["base"]["reason"], "record schema is not 1");
    assert_eq!(unreadable["base"]["commit"], "feedfacecafe");
}

#[test]
fn json_lists_every_change_and_group_and_they_add_up() {
    let base = record("c", 1_000, &[("a::f", 2, 600), ("a::gone", 1, 50)]);
    let head = record("c", 1_200, &[("a::f", 3, 900), ("a::new", 1, 40)]);
    let comparison = compare(&base.analysis, &head.analysis);
    let mut options = options(&["a".to_owned()]);
    options.top = 1;
    options.top_increase = 1;
    let value = json(
        &head,
        Base::Found {
            commit: "feedfacecafe",
            path: None,
            comparison: &comparison,
            conditions: Some(&head.conditions),
        },
        &options,
    );
    // `top` and `top_increase` shape the table only.
    assert_eq!(value["changes"].as_array().unwrap().len(), 3);
    assert_eq!(value["groups"].as_array().unwrap().len(), 2);
    let deltas: i64 = value["changes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["delta"].as_i64().unwrap())
        .sum();
    assert_eq!(
        deltas + value["base"]["unattributed_delta"].as_i64().unwrap(),
        value["base"]["text_delta"].as_i64().unwrap()
    );
    let new = &value["changes"][1];
    assert_eq!(
        (
            new["key"].as_str(),
            new["status"].as_str(),
            new["class"].as_str()
        ),
        (Some("a::new"), Some("new"), Some("own"))
    );
    assert_eq!(value["changes"][2]["status"], "removed");
    assert_eq!(value["breakdown"]["own"], 940);
    assert_eq!(value["breakdown"]["own_given"], true);
    assert_eq!(value["target"]["commit"], "0123456789abcdef");
    assert_eq!(
        value["target"]["build_key"],
        crate::Conditions::new("", "", "", "c").build_key()
    );
}

/// An executable read without conditions (`show`) has no triple, rustc,
/// build conditions or commit: those are `null`, not empty strings.
#[test]
fn json_writes_unknown_conditions_as_null() {
    let mut head = record("", 1_200, &[("a::f", 3, 900)]);
    head.conditions = Conditions::new("app", "", "", "");
    head.commit = String::new();
    head.analysis.size_source = Some(crate::SizeSource::SymbolSize);
    let value = json(&head, Base::NotGiven, &RenderOptions::default());
    for key in ["triple", "rustc", "build_conditions", "build_key", "commit"] {
        assert!(value["target"][key].is_null(), "{key}: {value}");
    }
    assert_eq!(value["target"]["name"], "app");
    assert_eq!(value["target"]["size_source"], "symbol-size");
    assert_eq!(value["breakdown"]["own_given"], false);
}

/// Every key the JSON has is in the table of `docs/reference.md`, and every
/// key in the table is in the JSON, so the two cannot drift apart.
#[test]
fn json_keys_match_the_reference_table() {
    fn paths(
        value: &serde_json::Value,
        prefix: &str,
        out: &mut std::collections::BTreeSet<String>,
    ) {
        match value {
            serde_json::Value::Object(map) => {
                for (key, value) in map {
                    let path = if prefix.is_empty() {
                        key.clone()
                    } else {
                        format!("{prefix}.{key}")
                    };
                    out.insert(path.clone());
                    paths(value, &path, out);
                }
            }
            serde_json::Value::Array(items) => {
                for item in items {
                    paths(item, &format!("{prefix}[]"), out);
                }
            }
            _ => {}
        }
    }
    let base = record("c", 1_000, &[("a::f", 2, 600)]);
    let head = record("c", 1_200, &[("a::f", 3, 900)]);
    let comparison = compare(&base.analysis, &head.analysis);
    let value = json(
        &head,
        Base::Found {
            commit: "feedfacecafe",
            path: None,
            comparison: &comparison,
            conditions: Some(&head.conditions),
        },
        &RenderOptions::default(),
    );
    let mut actual = std::collections::BTreeSet::new();
    paths(&value, "", &mut actual);
    let reference = include_str!("../../docs/reference.md");
    let section = reference
        .split("### Report JSON keys")
        .nth(1)
        .expect("the reference has a table of report JSON keys");
    let documented: std::collections::BTreeSet<String> = section
        .lines()
        .skip_while(|line| !line.starts_with('|'))
        .take_while(|line| line.starts_with('|'))
        .filter_map(|line| {
            line.strip_prefix("| `")?
                .split_once('`')
                .map(|(key, _)| key.to_owned())
        })
        .collect();
    assert_eq!(actual, documented);
}

/// A package name (`my-app`) finds the crate (`my_app`) from the library as
/// from the command line.
#[test]
fn own_crates_read_dashes_as_underscores() {
    let mut head = record("c", 1_000, &[("my_app::f", 2, 300), ("my_appx::g", 1, 200)]);
    for group in &mut head.analysis.groups {
        group.crate_name = crate::group::crate_of(&group.key);
    }
    let split = breakdown(&head.analysis, &["my-app".to_owned()], &[]);
    assert_eq!((split.own, split.other), (300, 200));
    assert_eq!(
        breakdown(&head.analysis, &["my_app".to_owned()], &[]),
        split
    );
    assert_eq!(breakdown(&head.analysis, &["my-ap".to_owned()], &[]).own, 0);
}

fn found_with<'a>(
    head: &'a Record,
    comparison: &'a crate::Comparison,
    conditions: Option<&'a Conditions>,
) -> Base<'a> {
    let _ = head;
    Base::Found {
        commit: "feedfacecafe",
        path: None,
        comparison,
        conditions,
    }
}

/// Records built under other conditions are still compared, and every
/// difference is stated in the text and the JSON.
#[test]
fn a_base_under_other_conditions_is_compared_and_the_differences_named() {
    let base = record("profile=release", 1_000, &[("a::f", 2, 600)]);
    let mut head = record("profile=dist", 1_200, &[("a::f", 3, 900)]);
    head.conditions.rustc = "rustc 1.101.0".to_owned();
    let comparison = compare(&base.analysis, &head.analysis);
    let options = RenderOptions::default();
    let text = render_text(
        &head,
        found_with(&head, &comparison, Some(&base.conditions)),
        &options,
    );
    assert!(
        text.contains("  conditions differ: rustc 1.100.1 -> rustc 1.101.0, build conditions profile=release -> profile=dist\n"),
        "{text}"
    );
    assert!(text.contains("a::f  copies 2→3"), "{text}");
    let value = json(
        &head,
        found_with(&head, &comparison, Some(&base.conditions)),
        &options,
    );
    assert_eq!(value["base"]["conditions"], "differ");
    assert_eq!(
        value["base"]["conditions_differ"],
        serde_json::json!(["rustc", "build_conditions"])
    );
    assert_eq!(value["changes"].as_array().unwrap().len(), 1);

    let same = render_text(
        &head,
        found_with(&head, &comparison, Some(&head.conditions)),
        &options,
    );
    assert!(!same.contains("conditions"), "{same}");
    let value = json(
        &head,
        found_with(&head, &comparison, Some(&head.conditions)),
        &options,
    );
    assert_eq!(value["base"]["conditions"], "same");
    assert_eq!(value["base"]["conditions_differ"], serde_json::json!([]));

    // An executable has no conditions: the comparison says so.
    let unknown = render_text(&head, found_with(&head, &comparison, None), &options);
    assert!(
        unknown.contains("  conditions: not known (an executable records none)\n"),
        "{unknown}"
    );
    let value = json(&head, found_with(&head, &comparison, None), &options);
    assert_eq!(value["base"]["conditions"], "unknown");
    assert_eq!(value["base"]["conditions_differ"], serde_json::json!([]));
    let none = json(&head, Base::NotGiven, &options);
    assert!(none["base"]["conditions"].is_null());
    assert!(none["base"]["conditions_differ"].is_null());
}

fn crates(head: &mut Record) {
    for group in &mut head.analysis.groups {
        group.crate_name = crate::group::crate_of(&group.key);
    }
}

/// `--std-crates` moves a crate the standard library brings along from
/// other to std, in the breakdown and in each row's class.
#[test]
fn std_crates_count_as_std() {
    let mut head = record(
        "c",
        1_000,
        &[
            ("app::f", 2, 300),
            ("rustc_demangle::v0::p", 2, 200),
            ("core::h", 3, 100),
        ],
    );
    crates(&mut head);
    let own = ["app".to_owned()];
    let before = breakdown(&head.analysis, &own, &[]);
    assert_eq!((before.own, before.std, before.other), (300, 100, 200));
    let after = breakdown(&head.analysis, &own, &["rustc-demangle".to_owned()]);
    assert_eq!((after.own, after.std, after.other), (300, 300, 0));
    // A crate given as both own and std counts as std.
    let both = breakdown(&head.analysis, &["app".to_owned()], &["app".to_owned()]);
    assert_eq!((both.own, both.std), (0, 400));
    let mut options = options(&own);
    options.std_crates = vec!["rustc_demangle".to_owned()];
    let value = json(&head, Base::NotGiven, &options);
    assert_eq!(value["breakdown"]["std"], 300);
    let demangle = value["groups"]
        .as_array()
        .unwrap()
        .iter()
        .find(|g| g["crate"] == "rustc_demangle")
        .unwrap();
    assert_eq!(demangle["class"], "std");
}

/// Filtering lists fewer rows but never changes a total, says how it
/// filtered, and selecting everything is the same as not filtering.
#[test]
fn scope_and_filter_narrow_the_rows_and_not_the_totals() {
    let mut base = record(
        "c",
        2_000,
        &[("app::f", 2, 300), ("dep::g", 2, 200), ("core::h", 2, 100)],
    );
    let mut head = record(
        "c",
        2_400,
        &[
            ("app::f", 3, 450),
            ("app::k", 2, 150),
            ("dep::g", 3, 300),
            ("core::h", 3, 150),
        ],
    );
    crates(&mut base);
    crates(&mut head);
    let comparison = compare(&base.analysis, &head.analysis);
    let found = Base::Found {
        commit: "feedfacecafe",
        path: None,
        comparison: &comparison,
        conditions: Some(&head.conditions),
    };
    let plain = options(&["app".to_owned()]);
    let rows = |text: &str| -> Vec<String> {
        text.lines()
            .filter(|l| {
                l.ends_with("::f")
                    || l.ends_with("::k")
                    || l.ends_with("::g")
                    || l.ends_with("::h")
                    || l.contains("→")
            })
            .map(str::to_owned)
            .collect()
    };
    let all_text = render_text(&head, found, &plain);
    assert!(!all_text.contains("filtered:"), "{all_text}");

    // Every class selected, no filter: the same report.
    let mut every = plain.clone();
    every.scope = crate::Scope::default();
    assert_eq!(render_text(&head, found, &every), all_text);
    assert_eq!(
        super::render_json(&head, found, &every),
        super::render_json(&head, found, &plain)
    );

    let mut own = plain.clone();
    own.scope = crate::Scope::none();
    own.scope.own = true;
    let text = render_text(&head, found, &own);
    assert!(
        text.contains("  filtered: --scope own  (2 of 4 groups)\n"),
        "{text}"
    );
    for row in rows(&text) {
        assert!(row.contains("app::"), "{row}");
        assert!(
            rows(&all_text).contains(&row),
            "a filtered row is a row of the whole: {row}"
        );
    }
    // The totals do not move.
    for line in [
        "__text 2,400 B",
        "breakdown: own 600 B  other 300 B  std 150 B",
    ] {
        assert!(text.contains(line), "{text}");
    }

    let mut matched = plain.clone();
    matched.set_filter("::[gh]$").expect("valid");
    let text = render_text(&head, found, &matched);
    assert!(
        text.contains("  filtered: --filter '::[gh]$'  (2 of 4 groups)\n"),
        "{text}"
    );
    assert!(!text.contains("app::f"), "{text}");
    assert!(text.contains("dep::g"), "{text}");

    let value = json(&head, found, &matched);
    assert_eq!(value["groups"].as_array().unwrap().len(), 2);
    assert_eq!(value["changes"].as_array().unwrap().len(), 2);
    assert_eq!(value["filter"]["regex"], "::[gh]$");
    assert_eq!(
        value["filter"]["scope"],
        serde_json::json!(["own", "std", "other"])
    );
    assert_eq!(
        (
            value["filter"]["shown"].as_u64(),
            value["filter"]["total"].as_u64()
        ),
        (Some(2), Some(4))
    );
    assert_eq!(value["breakdown"]["own"], 600);
    assert_eq!(value["base"]["text_delta"], 400);
    let whole = json(&head, found, &plain);
    assert!(whole["filter"]["regex"].is_null());
    assert_eq!(whole["filter"]["shown"], 4);

    let mut bad = plain.clone();
    let error = bad.set_filter("(").expect_err("invalid");
    assert_eq!(error.kind(), crate::ErrorKind::InvalidFilter);
    assert!(std::error::Error::source(&error).is_some());
    assert_eq!(bad.filter(), None);
}

/// Names that are not ASCII match by their literal characters and by `.`;
/// `\w` is ASCII only (`regex-lite`).
#[test]
fn the_filter_matches_names_that_are_not_ascii() {
    let mut head = record("c", 1_000, &[("app::名前", 2, 300), ("app::name", 2, 200)]);
    crates(&mut head);
    let listed = |pattern: &str| -> Vec<String> {
        let mut options = RenderOptions::default();
        options.set_filter(pattern).expect("valid");
        let value = json(&head, Base::NotGiven, &options);
        value["groups"]
            .as_array()
            .unwrap()
            .iter()
            .map(|g| g["key"].as_str().unwrap().to_owned())
            .collect()
    };
    assert_eq!(listed("名前$"), ["app::名前"]);
    assert_eq!(listed("^app::..$"), ["app::名前"]);
    assert_eq!(listed(r"^app::\w+$"), ["app::name"]);
}

/// `--rustc "$(rustc -V)"` passes `rustc 1.100.1 (...)`; the heading does
/// not write `rustc` twice, and a bare version still gets the word.
#[test]
fn the_heading_names_rustc_once() {
    let mut head = record("c", 1_000, &[("a::f", 2, 600)]);
    head.conditions.rustc = "rustc 1.100.1 (20ddd0171 2026-11-25)".to_owned();
    let text = render_text(&head, Base::NotGiven, &RenderOptions::default());
    assert!(
        text.starts_with(
            "mono-watch: app (aarch64-apple-darwin, rustc 1.100.1 (20ddd0171 2026-11-25))\n"
        ),
        "{text}"
    );
    head.conditions.rustc = "1.100.1".to_owned();
    let text = render_text(&head, Base::NotGiven, &RenderOptions::default());
    assert!(
        text.starts_with("mono-watch: app (aarch64-apple-darwin, rustc 1.100.1)\n"),
        "{text}"
    );
}

/// A diff from an executable has no base commit: the text names the path,
/// the JSON has `commit` null and the path in `path`.
#[test]
fn an_executable_base_is_named_by_its_path() {
    let head = record("c", 1_000, &[("a::f", 2, 600)]);
    let comparison = compare(&head.analysis, &head.analysis);
    let path = std::path::Path::new("old/app");
    let base = Base::Found {
        commit: "",
        path: Some(path),
        comparison: &comparison,
        conditions: None,
    };
    let text = render_text(&head, base, &RenderOptions::default());
    assert!(text.contains("\n  base old/app\n"), "{text}");
    let value = json(&head, base, &RenderOptions::default());
    assert!(value["base"]["commit"].is_null(), "{value}");
    assert_eq!(value["base"]["path"], "old/app");
    let value = json(&head, Base::NotGiven, &RenderOptions::default());
    assert!(value["base"]["path"].is_null());
}

/// The `filtered:` line quotes the pattern for a POSIX shell.
#[test]
fn the_filtered_line_quotes_a_quote() {
    let head = record("c", 1_000, &[("a::f", 2, 600)]);
    let mut options = RenderOptions::default();
    options.set_filter("it's").expect("valid");
    let text = render_text(&head, Base::NotGiven, &options);
    assert!(
        text.contains("  filtered: --filter 'it'\\''s'  (0 of 1 groups)\n"),
        "{text}"
    );
}

#[test]
fn report_escapes_control_characters_in_symbol_names() {
    let head = record("c", 100, &[("a::\u{1b}[31m\n行", 2, 50)]);
    let options = options(&[]);
    let text = render_text(&head, Base::NotGiven, &options);
    assert!(!text.contains('\u{1b}'));
    assert!(text.contains(r"a::\u{1b}[31m\n行"), "{text}");
    let json: serde_json::Value =
        serde_json::from_str(&super::render_json(&head, Base::NotGiven, &options)).unwrap();
    assert_eq!(json["groups"][0]["key"], "a::\u{1b}[31m\n行");
}

#[test]
fn numeric_date_labels_are_not_shortened_as_hashes() {
    let report = render_text(
        &record("release", 100, &[("a::f", 1, 10)]),
        Base::Missing {
            commit: "20261220093000",
        },
        &options(&[]),
    );
    assert!(
        report.contains("base: missing (20261220093000)"),
        "{report}"
    );
}
