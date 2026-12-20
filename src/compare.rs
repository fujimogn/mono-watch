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
    before_crate: Option<String>,
    after_crate: Option<String>,
}

impl Change {
    #[must_use]
    pub fn delta(&self) -> i64 {
        signed(self.after_bytes) - signed(self.before_bytes)
    }

    /// The crate recorded for this group in the baseline.
    #[must_use]
    pub fn before_crate(&self) -> Option<&str> {
        self.before_crate.as_deref()
    }

    /// The crate recorded for this group in the current analysis.
    #[must_use]
    pub fn after_crate(&self) -> Option<&str> {
        self.after_crate.as_deref()
    }

    /// The current crate, or the baseline crate for a removed group.
    #[must_use]
    pub fn crate_name(&self) -> Option<&str> {
        self.after_crate().or_else(|| self.before_crate())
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

impl Comparison {
    pub(crate) fn attributed_to_traits(&self) -> Self {
        let mut report = self.clone();
        report.changes.retain_mut(|change| {
            if let Some(name) = crate::group::trait_attribution(&change.key) {
                for crate_name in [&mut change.before_crate, &mut change.after_crate]
                    .into_iter()
                    .flatten()
                {
                    crate_name.clear();
                    crate_name.push_str(name);
                }
            }

            change.before_crate != change.after_crate
                || change.before_bytes != change.after_bytes
                || change.before_copies != change.after_copies
        });
        report
    }
}

/// Compares two analyses group by group.
#[must_use]
pub fn compare(base: &Analysis, head: &Analysis) -> Comparison {
    let mut groups = BTreeMap::<&str, (Option<&crate::Group>, Option<&crate::Group>)>::new();
    for group in &base.groups {
        groups.entry(&group.key).or_default().0 = Some(group);
    }
    for group in &head.groups {
        groups.entry(&group.key).or_default().1 = Some(group);
    }
    let mut changes: Vec<Change> = groups
        .into_iter()
        .filter(|(_, (before, after))| before != after)
        .map(|(key, (before, after))| Change {
            key: key.to_owned(),
            before_copies: before.map_or(0, |group| group.copies),
            after_copies: after.map_or(0, |group| group.copies),
            before_bytes: before.map_or(0, |group| group.bytes),
            after_bytes: after.map_or(0, |group| group.bytes),
            before_crate: before.map(|group| group.crate_name.clone()),
            after_crate: after.map(|group| group.crate_name.clone()),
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

pub(crate) fn signed(value: u64) -> i64 {
    i64::try_from(value).unwrap_or(i64::MAX)
}

#[cfg(test)]
mod tests;
