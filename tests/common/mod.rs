use std::ffi::{OsStr, OsString};
use std::path::Path;

pub(crate) fn track_args(
    binary: &Path,
    cache: &Path,
    commit: &str,
    conditions: &str,
    extra: &[&str],
) -> Vec<OsString> {
    [
        OsStr::new("track"),
        binary.as_os_str(),
        OsStr::new("--name"),
        OsStr::new("app"),
        OsStr::new("--triple"),
        OsStr::new("t"),
        OsStr::new("--rustc"),
        OsStr::new("r"),
        OsStr::new("--build-conditions"),
        OsStr::new(conditions),
        OsStr::new("--commit"),
        OsStr::new(commit),
        OsStr::new("--cache-dir"),
        cache.as_os_str(),
    ]
    .into_iter()
    .chain(extra.iter().map(OsStr::new))
    .map(OsStr::to_owned)
    .collect()
}
