//! Differences between a baseline and the current analysis.

use std::collections::BTreeMap;

use crate::analysis::Analysis;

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
    #[derive(Default)]
    struct Counts {
        copies: u64,
        bytes: u64,
    }
    let mut groups: BTreeMap<&str, (Counts, Counts)> = BTreeMap::new();
    for group in &base.groups {
        groups.entry(&group.key).or_default().0 = Counts {
            copies: group.copies,
            bytes: group.bytes,
        };
    }
    for group in &head.groups {
        groups.entry(&group.key).or_default().1 = Counts {
            copies: group.copies,
            bytes: group.bytes,
        };
    }
    let mut changes: Vec<Change> = groups
        .into_iter()
        .filter(|(_, (before, after))| {
            signed(before.bytes) != signed(after.bytes) || before.copies != after.copies
        })
        .map(|(key, (before, after))| Change {
            key: key.to_owned(),
            before_copies: before.copies,
            after_copies: after.copies,
            before_bytes: before.bytes,
            after_bytes: after.bytes,
        })
        .collect();
    changes.sort_by(|a, b| b.delta().cmp(&a.delta()).then_with(|| a.key.cmp(&b.key)));
    Comparison {
        text_before: base.text_bytes,
        text_after: head.text_bytes,
        unattributed_delta: signed(head.unattributed_bytes()) - signed(base.unattributed_bytes()),
        changes,
    }
}

fn signed(value: u64) -> i64 {
    i64::try_from(value).unwrap_or(i64::MAX)
}

#[cfg(test)]
mod tests;
