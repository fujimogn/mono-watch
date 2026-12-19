//! Reports how much machine code each generic function produces in a built
//! Rust executable, and how that changed against a recorded baseline.
//!
//! The crate knows nothing about the repository that uses it: the caller
//! builds the executable and passes the paths, the cache directory and the
//! build conditions.
//!
//! In 0.1 the stable interface is the command line and the record JSON
//! (schema 1). The library types may change while the version is 0.x.

mod compare;
mod group;
mod read;
mod record;
#[cfg(test)]
mod reference;
mod report;

pub use compare::{Change, Comparison, compare};
pub use group::{crate_of, group_key};
pub use read::{
    Analysis, Function, Group, TextSection, analyze, analyze_file, analyze_pe, pe_pdb_path,
    text_section,
};
pub use record::{Record, build_key, cache_path, write_atomic};
pub use report::{Baseline, Breakdown, breakdown, render};
