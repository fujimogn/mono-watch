use super::{Baseline, breakdown, render};
use crate::compare::compare;
use crate::read::{Analysis, Group};
use crate::record::Record;

fn record(conditions: &str, text: u64, groups: &[(&str, u64, u64)]) -> Record {
    let groups: Vec<Group> = groups
        .iter()
        .map(|&(key, copies, bytes)| Group {
            key: key.to_owned(),
            krate: "a".to_owned(),
            copies,
            bytes,
        })
        .collect();
    Record {
        name: "app".to_owned(),
        triple: "aarch64-apple-darwin".to_owned(),
        rustc: "1.100.1".to_owned(),
        build_conditions: conditions.to_owned(),
        head: "0123456789abcdef".to_owned(),
        analysis: Analysis {
            section: "__text".to_owned(),
            text_bytes: text,
            file_bytes: text * 2,
            counted_bytes: groups.iter().map(|g| g.bytes).sum(),
            groups,
        },
    }
}

#[test]
fn report_shows_increases_unattributed_and_copies() {
    let base = record("c", 1_000, &[("a::f", 2, 600), ("a::gone", 1, 50)]);
    let head = record("c", 1_200, &[("a::f", 3, 900), ("a::new", 1, 40)]);
    let comparison = compare(&base.analysis, &head.analysis);
    let text = render(
        &head,
        Baseline::Found {
            commit: "feedfacecafe",
            comparison: &comparison,
        },
        20,
        5,
        &["a".to_owned()],
    );
    assert!(text.contains("base feedfacec (merge-base)"), "{text}");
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
    let text = render(
        &head,
        Baseline::Missing {
            commit: "feedfacecafe",
        },
        20,
        5,
        &[],
    );
    assert!(
        text.contains("no base (no record for merge-base feedfacec)"),
        "{text}"
    );
    assert!(!text.contains("top increases"), "{text}");
}

#[test]
fn breakdown_splits_own_dependencies_and_standard_and_adds_up() {
    let mut head = record(
        "c",
        1_000,
        &[("mine::f", 2, 300), ("dep::g", 1, 200), ("core::h", 3, 100)],
    );
    for group in &mut head.analysis.groups {
        group.krate = crate::group::crate_of(&group.key);
    }
    let split = breakdown(&head.analysis, &["mine".to_owned()]);
    assert_eq!(
        (
            split.own,
            split.dependencies,
            split.standard,
            split.unattributed
        ),
        (300, 200, 100, 400)
    );
    assert_eq!(
        split.own + split.dependencies + split.standard + split.unattributed,
        1_000
    );
    let text = render(&head, Baseline::NoMergeBase, 20, 5, &["mine".to_owned()]);
    assert!(
        text.contains("breakdown: own 300 B  deps 200 B  std 100 B  unattributed 400 B"),
        "{text}"
    );
    let unknown = render(&head, Baseline::NoMergeBase, 20, 5, &[]);
    assert!(
        unknown.contains("own (not given, counted as deps)  deps 500 B"),
        "{unknown}"
    );
}

#[test]
fn report_names_why_the_base_is_unusable() {
    let head = record("c", 1_200, &[("a::f", 3, 900)]);
    let text = render(
        &head,
        Baseline::Unreadable {
            commit: "feedfacecafe",
            reason: "record schema is not 1",
        },
        20,
        5,
        &[],
    );
    assert!(
        text.contains(
            "no base (record for merge-base feedfacec is unreadable: record schema is not 1)"
        ),
        "{text}"
    );
    let none = render(&head, Baseline::NoMergeBase, 20, 5, &[]);
    assert!(none.contains("no base (no merge-base)"), "{none}");
}
