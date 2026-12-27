//! The report of one executable: a table for people, JSON for programs.

use crate::analysis::Analysis;
use crate::classify::{Class, Scope, classify};
use crate::compare::{Comparison, compare};
use crate::error::Error;
use crate::record::{Conditions, Record};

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
    /// A read baseline with an explicit source. Group changes require matching
    /// known grouping rules. A baseline still provides a text-section total
    /// when a group comparison is omitted.
    Measured {
        base: &'a MeasuredBase<'a>,
        source: BaseSource,
        path: Option<&'a std::path::Path>,
    },
}

/// Where the measured baseline came from.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub enum BaseSource {
    Executable,
    Record,
}

impl BaseSource {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Executable => "executable",
            Self::Record => "record",
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Grouping {
    Same,
    Differ,
    Unknown,
}

impl Grouping {
    fn as_str(self) -> &'static str {
        match self {
            Self::Same => "same",
            Self::Differ => "differ",
            Self::Unknown => "unknown",
        }
    }
}

/// A baseline evaluated against the record that will be rendered as the
/// current result. Section sizes are available even when groups cannot be
/// compared.
#[derive(Debug)]
pub struct MeasuredBase<'a> {
    record: &'a Record,
    grouping: Grouping,
    comparison: Option<Comparison>,
}

impl<'a> MeasuredBase<'a> {
    #[must_use]
    pub fn new(record: &'a Record, head: &Record) -> Self {
        let grouping = match (record.grouping_rules(), head.grouping_rules()) {
            (Some(base), Some(head)) if base == head => Grouping::Same,
            (Some(_), Some(_)) => Grouping::Differ,
            _ => Grouping::Unknown,
        };
        let comparison =
            (grouping == Grouping::Same).then(|| compare(&record.analysis, &head.analysis));
        Self {
            record,
            grouping,
            comparison,
        }
    }

    /// The group-level comparison when both records use the same known rules.
    #[must_use]
    pub fn comparison(&self) -> Option<&Comparison> {
        self.comparison.as_ref()
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Condition {
    Triple,
    Rustc,
    BuildConditions,
}

/// How the build conditions of the head and the base compare.
#[derive(Clone, Debug, Eq, PartialEq)]
enum Agreement<'a> {
    Same,
    Differ {
        base: &'a Conditions,
        fields: Vec<Condition>,
    },
    /// One side is an executable, which records no conditions.
    Unknown,
}

fn agreement<'a>(head: &Conditions, base: Option<&'a Conditions>) -> Agreement<'a> {
    let Some(base) = base else {
        return Agreement::Unknown;
    };
    if !known(head) || !known(base) {
        return Agreement::Unknown;
    }
    let fields: Vec<_> = [
        (Condition::Triple, base.triple != head.triple),
        (Condition::Rustc, base.rustc != head.rustc),
        (
            Condition::BuildConditions,
            base.build_conditions != head.build_conditions,
        ),
    ]
    .into_iter()
    .filter_map(|(field, differs)| differs.then_some(field))
    .collect();
    if fields.is_empty() {
        Agreement::Same
    } else {
        Agreement::Differ { base, fields }
    }
}

/// Whether the conditions were given (an executable read by `show` or `diff`
/// has none).
pub(crate) fn known(conditions: &Conditions) -> bool {
    !(conditions.triple.is_empty() && conditions.rustc.is_empty())
}

impl<'a> Base<'a> {
    fn comparison(self) -> Option<&'a Comparison> {
        match self {
            Self::Found { comparison, .. } => Some(comparison),
            Self::Measured { base, .. } => base.comparison(),
            _ => None,
        }
    }

    fn conditions(self) -> Option<&'a Conditions> {
        match self {
            Self::Found { conditions, .. } => conditions,
            Self::Measured {
                base,
                source: BaseSource::Record,
                ..
            } => Some(&base.record.conditions),
            _ => None,
        }
    }

    fn text_before(self) -> Option<u64> {
        match self {
            Self::Found { comparison, .. } => Some(comparison.text_before),
            Self::Measured { base, .. } => Some(base.record.analysis.text_bytes),
            _ => None,
        }
    }
}

/// How crates are attributed in a report.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub enum CrateAttribution {
    /// Keep the crate already associated with each group. For a qualified
    /// method, this is the crate of the self type when known.
    Type,
    /// Use the defining crate of a qualified method's trait when known.
    Trait,
}

impl CrateAttribution {
    const fn as_str(self) -> &'static str {
        match self {
            Self::Type => "type",
            Self::Trait => "trait",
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
    /// An explicitly selected attribution mode. By default, use the
    /// recorded crates and omit the mode from the report. This affects only
    /// rendering. [`crate::breakdown()`] still uses the recorded crates.
    pub crate_attribution: Option<CrateAttribution>,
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
            crate_attribution: None,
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

fn render_in_attribution_view(
    analysis: &Analysis,
    comparison: Option<&Comparison>,
    options: &RenderOptions,
    render: impl FnOnce(&Analysis, Option<&Comparison>, &RenderOptions) -> String,
) -> String {
    if options.crate_attribution == Some(CrateAttribution::Trait) {
        render_trait_view(analysis, comparison, options, render)
    } else {
        render(analysis, comparison, options)
    }
}

/// Project stored results only for the opt-in view. Both renderers use the
/// projected names for their totals, classification, filtering and changes.
#[cold]
fn render_trait_view(
    analysis: &Analysis,
    comparison: Option<&Comparison>,
    options: &RenderOptions,
    render: impl FnOnce(&Analysis, Option<&Comparison>, &RenderOptions) -> String,
) -> String {
    let mut analysis = analysis.clone();
    for group in &mut analysis.groups {
        if let Some(name) = crate::group::trait_attribution(&group.key) {
            group.crate_name.clear();
            group.crate_name.push_str(name);
        }
    }
    let comparison = comparison.map(Comparison::attributed_to_traits);
    let mut options = options.clone();
    // An unknown crate is always classified as other in the trait view.
    options.own_crates.retain(|name| name != "?");
    options.std_crates.retain(|name| name != "?");
    render(&analysis, comparison.as_ref(), &options)
}

/// The class of a crate under `options`.
pub(crate) fn class(crate_name: &str, options: &RenderOptions) -> Class {
    classify(crate_name, &options.own_crates, &options.std_crates)
}

mod json;
mod text;

pub use json::{render_json, render_json_with_compiler};
pub use text::render_text;

#[cfg(test)]
mod tests;
