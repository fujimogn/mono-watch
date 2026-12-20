//! Classifies symbol bytes by where their crate code comes from.

use crate::analysis::Analysis;
use crate::group::STD_CRATE;

/// The classes of crate a report lists: own, `std` and other. All three by
/// default.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub struct Scope {
    pub own: bool,
    pub std: bool,
    pub other: bool,
}

impl Default for Scope {
    fn default() -> Self {
        Self {
            own: true,
            std: true,
            other: true,
        }
    }
}

impl Scope {
    /// No class; set the ones to list.
    #[must_use]
    pub fn none() -> Self {
        Self {
            own: false,
            std: false,
            other: false,
        }
    }

    pub(crate) fn contains(self, class: Class) -> bool {
        match class {
            Class::Own => self.own,
            Class::Std => self.std,
            Class::Other => self.other,
        }
    }

    /// `own,std,other`, the classes listed, in this order.
    pub(crate) fn names(self) -> Vec<&'static str> {
        [
            (self.own, Class::Own),
            (self.std, Class::Std),
            (self.other, Class::Other),
        ]
        .into_iter()
        .filter_map(|(on, name)| on.then_some(name.as_str()))
        .collect()
    }
}

/// Where a crate's code comes from.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Class {
    Own,
    Std,
    Other,
}

impl Class {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Own => "own",
            Self::Std => "std",
            Self::Other => "other",
        }
    }
}

/// Text bytes split by where the code comes from. The four parts add up to
/// the text section.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
#[non_exhaustive]
pub struct Breakdown {
    /// Groups whose crate is one of the caller's own crates.
    pub own: u64,
    /// `std`, `core`, `alloc`, and the crates given as `std`.
    pub std: u64,
    /// Every other crate, and symbols that are not Rust.
    pub other: u64,
    pub unattributed: u64,
}

/// Splits the text section of `analysis` by where the code comes from.
/// `own_crates` are the caller's crates, `std_crates` crates to count as
/// `std` besides `core`, `alloc` and `std`; `-` and `_` are the same in
/// both.
#[must_use]
pub fn breakdown(analysis: &Analysis, own_crates: &[String], std_crates: &[String]) -> Breakdown {
    let mut split = Breakdown {
        unattributed: analysis.unattributed_bytes(),
        ..Breakdown::default()
    };
    for group in &analysis.groups {
        let part = match classify(&group.crate_name, own_crates, std_crates) {
            Class::Own => &mut split.own,
            Class::Std => &mut split.std,
            Class::Other => &mut split.other,
        };
        *part += group.bytes;
    }
    split
}

pub(crate) fn classify(crate_name: &str, own_crates: &[String], std_crates: &[String]) -> Class {
    if crate_name == STD_CRATE || std_crates.iter().any(|c| same_crate(c, crate_name)) {
        Class::Std
    } else if own_crates.iter().any(|c| same_crate(c, crate_name)) {
        Class::Own
    } else {
        Class::Other
    }
}

/// Whether `given` names `crate_name`, reading `-` as `_` (a package name
/// for its crate name).
fn same_crate(given: &str, crate_name: &str) -> bool {
    given.len() == crate_name.len()
        && given
            .bytes()
            .zip(crate_name.bytes())
            .all(|(a, b)| a == b || (a == b'-' && b == b'_'))
}
