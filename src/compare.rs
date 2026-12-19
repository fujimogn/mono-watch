//! Differences between a baseline and the current analysis.

use std::collections::BTreeMap;

use crate::read::Analysis;

/// How one group changed. A group missing on one side has zero copies there.
#[derive(Clone, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub struct Change {
    pub key: String,
    pub before_copies: u64,
    pub after_copies: u64,
    pub before_bytes: u64,
    pub after_bytes: u64,
}

impl Change {
    #[must_use]
    pub fn delta(&self) -> i64 {
        signed(self.after_bytes) - signed(self.before_bytes)
    }

    /// Whether the group is new, removed or changed.
    #[must_use]
    pub fn status(&self) -> ChangeStatus {
        if self.before_copies == 0 {
            ChangeStatus::New
        } else if self.after_copies == 0 {
            ChangeStatus::Removed
        } else {
            ChangeStatus::Changed
        }
    }
}

/// See [`Change::status`].
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub enum ChangeStatus {
    /// No copy in the base.
    New,
    /// No copy any more.
    Removed,
    /// Copies on both sides, with another count or size.
    Changed,
}

impl ChangeStatus {
    /// A stable lowercase name: `new`, `removed` or `changed`.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::New => "new",
            Self::Removed => "removed",
            Self::Changed => "changed",
        }
    }
}

/// The text section difference split into groups and the unattributed rest.
///
/// The sum of every change's delta plus `unattributed_delta` equals
/// `text_delta`.
#[derive(Clone, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub struct Comparison {
    pub text_before: u64,
    pub text_after: u64,
    pub unattributed_delta: i64,
    /// Every changed group, largest increase first.
    pub changes: Vec<Change>,
}

impl Comparison {
    #[must_use]
    pub fn text_delta(&self) -> i64 {
        signed(self.text_after) - signed(self.text_before)
    }
}

/// Compares two analyses group by group.
#[must_use]
pub fn compare(base: &Analysis, head: &Analysis) -> Comparison {
    let mut groups: BTreeMap<&str, Change> = BTreeMap::new();
    for group in &base.groups {
        let change = groups
            .entry(&group.key)
            .or_insert_with(|| empty(&group.key));
        change.before_copies = group.copies;
        change.before_bytes = group.bytes;
    }
    for group in &head.groups {
        let change = groups
            .entry(&group.key)
            .or_insert_with(|| empty(&group.key));
        change.after_copies = group.copies;
        change.after_bytes = group.bytes;
    }
    let mut changes: Vec<Change> = groups
        .into_values()
        .filter(|c| c.delta() != 0 || c.before_copies != c.after_copies)
        .collect();
    changes.sort_by(|a, b| b.delta().cmp(&a.delta()).then_with(|| a.key.cmp(&b.key)));
    Comparison {
        text_before: base.text_bytes,
        text_after: head.text_bytes,
        unattributed_delta: signed(head.unattributed_bytes()) - signed(base.unattributed_bytes()),
        changes,
    }
}

fn empty(key: &str) -> Change {
    Change {
        key: key.to_owned(),
        before_copies: 0,
        after_copies: 0,
        before_bytes: 0,
        after_bytes: 0,
    }
}

fn signed(value: u64) -> i64 {
    i64::try_from(value).unwrap_or(i64::MAX)
}

#[cfg(test)]
mod tests;
