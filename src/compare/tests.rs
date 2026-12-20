use super::compare;
use crate::analysis::{Analysis, Group};

fn analysis(text: u64, groups: &[(&str, u64, u64)]) -> Analysis {
    let groups: Vec<Group> = groups
        .iter()
        .map(|&(key, copies, bytes)| Group {
            key: key.to_owned(),
            crate_name: "a".to_owned(),
            copies,
            bytes,
        })
        .collect();
    let counted_bytes = groups.iter().map(|g| g.bytes).sum();
    Analysis {
        grouping_rules: None,
        section: ".text".to_owned(),
        size_source: None,
        text_bytes: text,
        file_bytes: text * 2,
        counted_bytes,
        groups,
    }
}

#[test]
fn increases_come_first_and_new_and_removed_groups_are_kept() {
    let base = analysis(
        1_000,
        &[
            ("a::same", 1, 100),
            ("a::grow", 2, 200),
            ("a::gone", 1, 50),
            ("a::shrink", 3, 300),
        ],
    );
    let head = analysis(
        1_400,
        &[
            ("a::same", 1, 100),
            ("a::grow", 3, 500),
            ("a::new", 1, 80),
            ("a::shrink", 2, 250),
        ],
    );
    let comparison = compare(&base, &head);
    let order: Vec<(&str, i64)> = comparison
        .changes
        .iter()
        .map(|c| (c.key.as_str(), c.delta()))
        .collect();
    assert_eq!(
        order,
        [
            ("a::grow", 300),
            ("a::new", 80),
            ("a::gone", -50),
            ("a::shrink", -50)
        ]
    );
    let new = &comparison.changes[1];
    assert_eq!((new.before_copies, new.after_copies), (0, 1));
    assert_eq!(comparison.text_delta(), 400);
}

#[test]
fn group_deltas_and_unattributed_add_up_to_the_text_delta() {
    let base = analysis(1_000, &[("a::x", 2, 600), ("a::y", 1, 300)]);
    let head = analysis(1_250, &[("a::x", 3, 900), ("a::z", 1, 120)]);
    let comparison = compare(&base, &head);
    let groups: i64 = comparison.changes.iter().map(super::Change::delta).sum();
    assert_eq!(
        comparison.unattributed_delta,
        (1_250 - 1_020) - (1_000 - 900)
    );
    assert_eq!(
        groups + comparison.unattributed_delta,
        comparison.text_delta()
    );
}

#[test]
fn each_change_says_whether_it_is_new_removed_or_changed() {
    use super::ChangeStatus;
    let base = analysis(1_000, &[("a::kept", 1, 100), ("a::gone", 1, 50)]);
    let head = analysis(1_000, &[("a::kept", 2, 200), ("a::new", 1, 80)]);
    let comparison = compare(&base, &head);
    let statuses: Vec<(&str, ChangeStatus, &str)> = comparison
        .changes
        .iter()
        .map(|c| (c.key.as_str(), c.status(), c.status().as_str()))
        .collect();
    assert_eq!(
        statuses,
        [
            ("a::kept", ChangeStatus::Changed, "changed"),
            ("a::new", ChangeStatus::New, "new"),
            ("a::gone", ChangeStatus::Removed, "removed"),
        ]
    );
}
