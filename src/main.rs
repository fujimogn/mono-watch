//! `mono-watch`: show the duplicated functions of one executable, the
//! difference between two, or record one per commit and compare it with a
//! base record.
//!
//! Exit status, as Cargo and clap use them: 0 on success, 1 when an input
//! cannot be read or analyzed, 2 on a usage error. Either error is one line
//! on stderr (a usage error adds a pointer to `--help`). A record that
//! cannot be written is a note in the report, not a failure.

use std::io::{self, Read as _, Write as _};
use std::path::Path;
use std::process::ExitCode;

use mono_watch::{
    Base, Cache, Comparison, Conditions, Error, Lookup, ReadOptions, Record, analyze_file, compare,
    render_json, render_text,
};

mod cli;

use cli::{Diff, Display, Format, Request, Show, Track};

fn main() -> ExitCode {
    let request = match cli::parse(std::env::args().skip(1)) {
        Ok(request) => request,
        Err(error) => {
            eprintln!(
                "mono-watch: {}\n\nFor more information, try '--help'.",
                error.reason
            );
            return ExitCode::from(2);
        }
    };
    let display = match &request {
        Request::Show(show) => Some(&show.display),
        Request::Diff(diff) => Some(&diff.display),
        Request::Track(track) => Some(&track.display),
        Request::Help(_) | Request::Version => None,
    };
    if let Some(display) = display {
        note_empty_scope(display);
    }
    let result = match request {
        Request::Help(text) => Ok(format!("{text}\n")),
        Request::Version => Ok(concat!("mono-watch ", env!("CARGO_PKG_VERSION"), "\n").to_owned()),
        Request::Show(show) => run_show(&show),
        Request::Diff(diff) => run_diff(&diff),
        Request::Track(track) => run_track(&track),
    };
    match result {
        Ok(report) => write_stdout(&report),
        Err((what, reason)) => {
            eprintln!("mono-watch: {what}: {reason}");
            ExitCode::FAILURE
        }
    }
}

fn write_stdout(report: &str) -> ExitCode {
    let mut stdout = io::stdout().lock();
    match stdout
        .write_all(report.as_bytes())
        .and_then(|()| stdout.flush())
    {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) if error.kind() == io::ErrorKind::BrokenPipe => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("mono-watch: cannot write stdout: {error}");
            ExitCode::FAILURE
        }
    }
}

/// What an error is about (the file, or the name of a tracked executable)
/// and the one-line reason.
type Failure = (String, String);

/// Whether the record came with conditions (`track`), not from an
/// executable read without them.
fn known(record: &Record) -> bool {
    !(record.conditions.triple.is_empty() && record.conditions.rustc.is_empty())
}

/// `--scope own` alone lists nothing when no crate is named as own.
fn note_empty_scope(display: &Display) {
    let scope = &display.options.scope;
    if scope.own && !scope.std && !scope.other && display.options.own_crates.is_empty() {
        eprintln!("mono-watch: note: --scope own lists nothing without --own-crates");
    }
}

/// The report in the asked format.
fn render(head: &Record, base: Base<'_>, display: &Display) -> String {
    match display.format {
        Format::Text => render_text(head, base, &display.options),
        Format::Json => render_json(head, base, &display.options),
    }
}

fn read_options(pdb: Option<&Path>) -> ReadOptions {
    let mut options = ReadOptions::default();
    options.pdb = pdb.map(Path::to_owned);
    options
}

/// An executable as a record without conditions, named by its file name.
fn executable(path: &Path, pdb: Option<&Path>) -> Result<Record, Failure> {
    let analysis = analyze_file(path, &read_options(pdb)).map_err(|e| failure(path, &e))?;
    let name = path.file_name().map_or_else(
        || path.display().to_string(),
        |n| n.to_string_lossy().into_owned(),
    );
    Ok(Record::new(Conditions::new(name, "", "", ""), "", analysis))
}

fn failure(path: &Path, error: &Error) -> Failure {
    (path.display().to_string(), error.report())
}

/// A record JSON (its first byte that is not white space is `{`) or an
/// executable.
fn record_or_executable(path: &Path, pdb: Option<&Path>) -> Result<Record, Failure> {
    let io = |error: std::io::Error| {
        (
            path.display().to_string(),
            format!("cannot read {}: {error}", path.display()),
        )
    };
    let mut head = [0u8; 64];
    let mut file = std::fs::File::open(path).map_err(io)?;
    let length = file.read(&mut head).map_err(io)?;
    let is_json = head[..length]
        .iter()
        .find(|b| !b.is_ascii_whitespace())
        .is_some_and(|&b| b == b'{');
    if !is_json {
        return executable(path, pdb);
    }
    let text = std::fs::read_to_string(path).map_err(io)?;
    Record::from_json_str(&text).map_err(|e| failure(path, &e))
}

fn run_show(show: &Show) -> Result<String, Failure> {
    let head = executable(&show.file, show.pdb.as_deref())?;
    Ok(render(&head, Base::NotGiven, &show.display))
}

/// Old records and legacy symbols may have closure keys without ordinals.
fn note_closure_keys(comparison: &Comparison) {
    let unnumbered: std::collections::BTreeMap<_, _> = comparison
        .changes
        .iter()
        .filter(|change| change.key.contains("{closure}"))
        .map(|change| (change.key.as_str(), change))
        .collect();
    if unnumbered.is_empty() {
        return;
    }
    let numbered = regex_lite::Regex::new(r"\{closure#[0-9]+\}").expect("closure marker");
    if comparison.changes.iter().any(|change| {
        let old_key = numbered.replace_all(&change.key, "{closure}");
        old_key != change.key
            && unnumbered.get(old_key.as_ref()).is_some_and(|old| {
                (old.before_copies > 0 && change.after_copies > 0)
                    || (old.after_copies > 0 && change.before_copies > 0)
            })
    }) {
        eprintln!(
            "mono-watch: note: closure keys differ in numbering; regenerate both records from their executables with the same mono-watch version before comparing closure groups"
        );
    }
}

fn run_diff(diff: &Diff) -> Result<String, Failure> {
    let old = record_or_executable(&diff.old, diff.pdb_old.as_deref())?;
    let new = record_or_executable(&diff.new, diff.pdb_new.as_deref())?;
    let comparison = compare(&old.analysis, &new.analysis);
    note_closure_keys(&comparison);
    // An executable has no commit; its path names it instead.
    let base = Base::Found {
        commit: &old.commit,
        path: old.commit.is_empty().then_some(diff.old.as_path()),
        comparison: &comparison,
        conditions: known(&old).then_some(&old.conditions),
    };
    Ok(render(&new, base, &diff.display))
}

fn run_track(track: &Track) -> Result<String, Failure> {
    let conditions = Conditions::new(
        &track.name,
        &track.triple,
        &track.rustc,
        &track.build_conditions,
    );
    let analysis = analyze_file(&track.file, &read_options(track.pdb.as_deref()))
        .map_err(|e| (track.name.clone(), e.report()))?;
    let head = Record::new(conditions, &track.commit, analysis);
    let cache = Cache::new(&track.cache_dir);
    // Writing is a side effect of the report; a failure is noted in it.
    let mut notes = Vec::new();
    if track.record
        && let Err(reason) = cache.store(&head)
    {
        notes.push(format!("  note: record not saved: {}\n", reason.report()));
    }
    if let Some(path) = &track.record_out
        && let Err(reason) = head.write_to(path)
    {
        notes.push(format!("  note: record not written: {}\n", reason.report()));
    }
    let loaded = track
        .base
        .as_deref()
        .map(|commit| (commit, cache.load(&head.conditions, commit)));
    let comparison = match &loaded {
        Some((_, Lookup::Found(base))) => Some(compare(&base.analysis, &head.analysis)),
        _ => None,
    };
    if let Some(comparison) = &comparison {
        note_closure_keys(comparison);
    }
    let base = match (&loaded, &comparison) {
        (None, _) => Base::NotGiven,
        // The base record was found under the head's own conditions.
        (Some((commit, _)), Some(comparison)) => Base::Found {
            commit,
            path: None,
            comparison,
            conditions: Some(&head.conditions),
        },
        (Some((commit, Lookup::Unreadable { error, .. })), None) => {
            Base::Unreadable { commit, error }
        }
        (Some((commit, _)), None) => Base::Missing { commit },
    };
    let mut report = render(&head, base, &track.display);
    match track.display.format {
        Format::Text => report.extend(notes),
        // stdout stays one JSON document; the notes go to stderr.
        Format::Json => notes
            .iter()
            .for_each(|note| eprint!("mono-watch: {}", note.trim_start())),
    }
    Ok(report)
}
