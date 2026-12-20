//! The report of one executable: a table for people, JSON for programs.

use crate::compare::Comparison;
use crate::error::Error;
use crate::read::Analysis;
use crate::record::Conditions;

/// What is known about the record to compare with.
#[derive(Clone, Copy, Debug)]
#[non_exhaustive]
pub enum Base<'a> {
    /// No base was asked for.
    NotGiven,
    /// No record of the commit under the same conditions.
    Missing { commit: &'a str },
    /// A record exists but cannot be used (broken file, other schema).
    Unreadable { commit: &'a str, error: &'a Error },
    /// A record or executable to compare with. `conditions` are the base's
    /// build conditions, or `None` for an executable, which records none.
    /// Conditions that differ from the head's are named in the report; the
    /// comparison is made either way.
    Found {
        /// The base commit; empty for an executable, which has none.
        commit: &'a str,
        /// The file the base was read from, when it has no commit.
        path: Option<&'a std::path::Path>,
        comparison: &'a Comparison,
        conditions: Option<&'a Conditions>,
    },
}

/// How the build conditions of the head and the base compare.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum Agreement {
    Same,
    /// The JSON names of the conditions that differ, in a fixed order.
    Differ(Vec<&'static str>),
    /// One side is an executable, which records no conditions.
    Unknown,
}

/// Compares the conditions of `head` with the base's.
pub(crate) fn agreement(head: &Conditions, base: Option<&Conditions>) -> Agreement {
    let Some(base) = base else {
        return Agreement::Unknown;
    };
    if !known(head) || !known(base) {
        return Agreement::Unknown;
    }
    let differ: Vec<&'static str> = [
        ("triple", base.triple != head.triple),
        ("rustc", base.rustc != head.rustc),
        (
            "build_conditions",
            base.build_conditions != head.build_conditions,
        ),
    ]
    .into_iter()
    .filter_map(|(name, differs)| differs.then_some(name))
    .collect();
    if differ.is_empty() {
        Agreement::Same
    } else {
        Agreement::Differ(differ)
    }
}

/// Whether the conditions were given (an executable read by `show` or `diff`
/// has none).
pub(crate) fn known(conditions: &Conditions) -> bool {
    !(conditions.triple.is_empty() && conditions.rustc.is_empty())
}

impl Base<'_> {
    fn comparison(&self) -> Option<&Comparison> {
        match self {
            Self::Found { comparison, .. } => Some(comparison),
            _ => None,
        }
    }
}

/// What the report shows. Build it from `RenderOptions::default()` and set
/// the fields you need; new fields come with a default.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct RenderOptions {
    /// Rows in the table of duplicated functions; 0 shows every row.
    pub top: usize,
    /// Rows in the table of increases; 0 shows every row.
    pub top_increase: usize,
    /// Crates counted as the caller's own. `-` and `_` are the same here,
    /// so a package name (`my-app`) and a crate name (`my_app`) both work.
    pub own_crates: Vec<String>,
    /// Crates counted as `std` besides `core`, `alloc` and `std` (crates the
    /// standard library brings along, such as `rustc_demangle`). `-` and `_`
    /// are the same here.
    pub std_crates: Vec<String>,
    /// Which classes of crate the tables and the JSON list. The totals
    /// (text section, breakdown) always count everything.
    pub scope: Scope,
    filter: Option<regex_lite::Regex>,
}

impl Default for RenderOptions {
    fn default() -> Self {
        Self {
            top: 20,
            top_increase: 5,
            own_crates: Vec::new(),
            std_crates: Vec::new(),
            scope: Scope::default(),
            filter: None,
        }
    }
}

impl RenderOptions {
    /// Lists only the groups whose key matches `pattern`, a regular
    /// expression in the syntax of the `regex-lite` crate (unanchored:
    /// `^app::` for keys that start with `app::`). Literals and `.` match any
    /// character; the classes `\w`, `\d`, `\s` and case folding are ASCII
    /// only. The totals still count everything.
    ///
    /// # Errors
    /// An [`ErrorKind::InvalidFilter`](crate::ErrorKind::InvalidFilter)
    /// error when `pattern` is not a valid regular expression.
    pub fn set_filter(&mut self, pattern: &str) -> Result<(), Error> {
        let regex = regex_lite::Regex::new(pattern).map_err(|error| {
            Error::new(
                crate::error::ErrorKind::InvalidFilter,
                format!("invalid --filter {pattern}"),
            )
            .with_source(error)
        })?;
        self.filter = Some(regex);
        Ok(())
    }

    /// The pattern given to [`RenderOptions::set_filter`], if any.
    #[must_use]
    pub fn filter(&self) -> Option<&str> {
        self.filter.as_ref().map(regex_lite::Regex::as_str)
    }

    /// Whether the tables and the JSON list every group.
    fn lists_all(&self) -> bool {
        self.filter.is_none() && self.scope == Scope::default()
    }

    /// Whether a group with this key and class is listed.
    fn shows(&self, key: &str, class: Class) -> bool {
        self.scope.contains(class) && self.filter.as_ref().is_none_or(|f| f.is_match(key))
    }
}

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

    fn contains(self, class: Class) -> bool {
        match class {
            Class::Own => self.own,
            Class::Std => self.std,
            Class::Other => self.other,
        }
    }

    /// `own,std,other`, the classes listed, in this order.
    fn names(self) -> Vec<&'static str> {
        [(self.own, "own"), (self.std, "std"), (self.other, "other")]
            .into_iter()
            .filter_map(|(on, name)| on.then_some(name))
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

/// The class of a crate under `options`.
pub(crate) fn class(crate_name: &str, options: &RenderOptions) -> Class {
    classify(crate_name, &options.own_crates, &options.std_crates)
}

fn classify(crate_name: &str, own_crates: &[String], std_crates: &[String]) -> Class {
    if crate_name == "std" || std_crates.iter().any(|c| same_crate(c, crate_name)) {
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

mod json;
mod text;

pub use json::render_json;
pub use text::render_text;

#[cfg(test)]
mod tests;
