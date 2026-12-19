//! `mono-watch`: show the duplicated functions of one executable, the
//! difference between two, or record one per commit and compare it with a
//! base record.
//!
//! Exit status: 0 on success, 2 when an input cannot be analyzed (the reason
//! is one line on stderr), 64 on a usage error. A record that cannot be
//! written is a note in the report, not a failure.

use std::io::Read as _;
use std::path::Path;
use std::process::ExitCode;

use mono_watch::{
    Base, Cache, Conditions, Error, Lookup, ReadOptions, Record, RenderOptions, analyze_file,
    compare, render_text,
};

mod cli;

use cli::{Diff, Display, Request, Show, Track};

fn main() -> ExitCode {
    let request = match cli::parse(std::env::args().skip(1)) {
        Ok(request) => request,
        Err(error) => {
            eprintln!("mono-watch: {}\n{}", error.reason, error.usage);
            return ExitCode::from(64);
        }
    };
    let result = match request {
        Request::Help(text) => {
            println!("{text}");
            return ExitCode::SUCCESS;
        }
        Request::Version => {
            println!("mono-watch {}", env!("CARGO_PKG_VERSION"));
            return ExitCode::SUCCESS;
        }
        Request::Show(show) => run_show(&show),
        Request::Diff(diff) => run_diff(&diff),
        Request::Track(track) => run_track(&track),
    };
    match result {
        Ok(report) => {
            print!("{report}");
            ExitCode::SUCCESS
        }
        Err((what, reason)) => {
            eprintln!("mono-watch: {what}: {reason}");
            ExitCode::from(2)
        }
    }
}

/// What an error is about (the file, or the name of a tracked executable)
/// and the one-line reason.
type Failure = (String, String);

fn render_options(display: &Display) -> RenderOptions {
    let mut options = RenderOptions::default();
    options.top = display.top;
    options.top_increase = display.top_increase;
    options.own_crates.clone_from(&display.own_crates);
    options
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
    Ok(Record::new(
        Conditions::new(name, "", "", ""),
        path.display().to_string(),
        analysis,
    ))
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
    Ok(render_text(
        &head,
        Base::NotGiven,
        &render_options(&show.display),
    ))
}

fn run_diff(diff: &Diff) -> Result<String, Failure> {
    let old = record_or_executable(&diff.old, diff.pdb_old.as_deref())?;
    let new = record_or_executable(&diff.new, diff.pdb_new.as_deref())?;
    let comparison = compare(&old.analysis, &new.analysis);
    let base = Base::Found {
        commit: &old.commit,
        comparison: &comparison,
    };
    Ok(render_text(&new, base, &render_options(&diff.display)))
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
    let base = match (&loaded, &comparison) {
        (None, _) => Base::NotGiven,
        (Some((commit, _)), Some(comparison)) => Base::Found { commit, comparison },
        (Some((commit, Lookup::Unreadable { error, .. })), None) => {
            Base::Unreadable { commit, error }
        }
        (Some((commit, _)), None) => Base::Missing { commit },
    };
    let mut report = render_text(&head, base, &render_options(&track.display));
    report.extend(notes);
    Ok(report)
}
