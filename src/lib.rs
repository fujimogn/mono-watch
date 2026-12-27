//! Reports how much machine code each generic function produces in a built
//! Rust executable, and how that changed against another build.
//!
//! The crate knows nothing about the repository that uses it: the caller
//! builds the executable and passes the paths, the record directory and the
//! build conditions. It reads no environment variable and no configuration
//! file.
//!
//! ```no_run
//! use mono_watch::{Base, Cache, Conditions, ReadOptions, Record, RenderOptions};
//!
//! let analysis = mono_watch::analyze_file("target/release/app".as_ref(), &ReadOptions::default())?;
//! let conditions = Conditions::new("app", "x86_64-unknown-linux-gnu", "rustc 1.100.1 (20ddd0171 2026-11-25)", "");
//! let record = Record::new(conditions, "0123abc", analysis);
//! Cache::new("records").store(&record)?;
//! let mut options = RenderOptions::default();
//! options.own_crates = vec!["app".to_owned()];
//! print!("{}", mono_watch::render_text(&record, Base::NotGiven, &options));
//! # Ok::<(), mono_watch::Error>(())
//! ```

mod analysis;
mod classify;
mod compare;
mod error;
mod group;
mod json;
mod read;
mod record;
#[cfg(test)]
mod reference;
mod report;
#[cfg(test)]
mod test_support;

pub use analysis::{Analysis, Group, SizeSource};
pub use classify::{Breakdown, Scope, breakdown};
pub use compare::{Change, ChangeStatus, Comparison, compare};
pub use error::{Error, ErrorKind};
pub use read::{
    DetectedRustc, ReadOptions, analyze, analyze_file, analyze_file_with_compiler, analyze_pe,
};
pub use record::{Cache, Conditions, Lookup, Record};
pub use report::{
    Base, BaseSource, CrateAttribution, MeasuredBase, RenderOptions, render_json,
    render_json_with_compiler, render_text,
};
