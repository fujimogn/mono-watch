//! `mono-watch`: show the duplicated functions of one executable, the
//! difference between two, or record one per commit and compare it with a
//! base record.
//!
//! Exit status, as Cargo and clap use them: 0 on success, 1 when an input
//! cannot be read or analyzed, 2 on a usage error. Either error is one line
//! on stderr (a usage error adds a pointer to `--help`). A record that
//! cannot be written is a note in the report, not a failure.

use std::io::{self, BufRead as _, Read as _, Write as _};
use std::path::Path;
use std::process::ExitCode;

use mono_watch::{
    Base, BaseSource, Cache, Comparison, Conditions, Error, Lookup, ReadOptions, Record,
    analyze_file, compare, render_json, render_text,
};

mod cli;

use cli::{Diff, Display, Format, Request, Show, Track};

const EXIT_USAGE: u8 = 2;

fn main() -> ExitCode {
    let request = match cli::parse(std::env::args_os().skip(1)) {
        Ok(request) => request,
        Err(error) => {
            eprintln!(
                "mono-watch: {}\n\nFor more information, try '--help'.",
                error.reason
            );
            return ExitCode::from(EXIT_USAGE);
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
    Ok(Record::new(Conditions::new(name, "", "", ""), "", analysis).with_current_grouping_rules())
}

fn failure(path: &Path, error: &Error) -> Failure {
    (path.display().to_string(), error.report())
}

/// A record JSON or an executable. Open a record source just once, including
/// when it is a pipe. A literal "-" reads a record from standard input.
fn record_or_executable(path: &Path, pdb: Option<&Path>) -> Result<(Record, BaseSource), Failure> {
    let io = |error: io::Error| {
        (
            path.display().to_string(),
            format!("cannot read {}: {error}", path.display()),
        )
    };
    let mut text = String::new();
    if path == Path::new("-") {
        io::stdin().lock().read_to_string(&mut text).map_err(io)?;
    } else {
        let mut input = io::BufReader::new(std::fs::File::open(path).map_err(io)?);
        loop {
            let bytes = input.fill_buf().map_err(io)?;
            match bytes.iter().find(|byte| !byte.is_ascii_whitespace()) {
                Some(b'{') => break,
                Some(_) => {
                    return executable(path, pdb).map(|record| (record, BaseSource::Executable));
                }
                None if bytes.is_empty() => {
                    return executable(path, pdb).map(|record| (record, BaseSource::Executable));
                }
                None => {
                    let consumed = bytes.len();
                    input.consume(consumed);
                }
            }
        }
        input.read_to_string(&mut text).map_err(io)?;
    }
    Record::from_json_str(&text)
        .map(|record| (record, BaseSource::Record))
        .map_err(|e| failure(path, &e))
}

fn run_show(show: &Show) -> Result<String, Failure> {
    let head = executable(&show.file, show.pdb.as_deref())?;
    Ok(render(&head, Base::NotGiven, &show.display))
}

/// Old records and legacy symbols may have closure keys without ordinals.
fn closure_keys_differ(comparison: &Comparison) -> bool {
    let unnumbered: std::collections::BTreeMap<_, _> = comparison
        .changes
        .iter()
        .filter(|change| change.key.contains("{closure}"))
        .map(|change| (change.key.as_str(), change))
        .collect();
    if unnumbered.is_empty() {
        return false;
    }
    let numbered = regex_lite::Regex::new(r"\{closure#[0-9]+\}").expect("closure marker");
    comparison.changes.iter().any(|change| {
        let old_key = numbered.replace_all(&change.key, "{closure}");
        old_key != change.key
            && unnumbered.get(old_key.as_ref()).is_some_and(|old| {
                (old.before_copies > 0 && change.after_copies > 0)
                    || (old.after_copies > 0 && change.before_copies > 0)
            })
    })
}

fn note_closure_keys(comparison: &Comparison) {
    if closure_keys_differ(comparison) {
        eprintln!(
            "mono-watch: note: closure keys differ in numbering; regenerate both records from their executables with the same mono-watch version before comparing closure groups"
        );
    }
}

fn compare_records(base: &Record, head: &Record) -> Option<Comparison> {
    if base.grouping_rules().is_none() || base.grouping_rules() != head.grouping_rules() {
        return None;
    }
    let comparison = compare(&base.analysis, &head.analysis);
    note_closure_keys(&comparison);
    Some(comparison)
}

fn run_diff(diff: &Diff) -> Result<String, Failure> {
    let (old, source) = record_or_executable(&diff.old, diff.pdb_old.as_deref())?;
    let (new, _) = record_or_executable(&diff.new, diff.pdb_new.as_deref())?;
    let comparison = compare_records(&old, &new);
    let base = Base::Measured {
        record: &old,
        source,
        path: Some(diff.old.as_path()),
        comparison: comparison.as_ref(),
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
    let head = Record::new(conditions, &track.commit, analysis).with_current_grouping_rules();
    let cache = Cache::new(&track.cache_dir);
    let loaded = track
        .base
        .as_deref()
        .map(|commit| (commit, cache.load(&head.conditions, commit)));
    let notes = save_track_records(track, &head, &cache);
    let comparison;
    let base = match &loaded {
        None => Base::NotGiven,
        Some((_, Lookup::Found(base))) => {
            comparison = compare_records(base, &head);
            Base::Measured {
                record: base,
                source: BaseSource::Record,
                path: None,
                comparison: comparison.as_ref(),
            }
        }
        Some((commit, Lookup::Unreadable { error, .. })) => Base::Unreadable { commit, error },
        Some((commit, _)) => Base::Missing { commit },
    };
    let mut report = render(&head, base, &track.display);
    for note in notes {
        match track.display.format {
            Format::Text => {
                report.push_str("  note: ");
                report.push_str(&note);
                report.push('\n');
            }
            // stdout stays one JSON document; the notes go to stderr.
            Format::Json => eprintln!("mono-watch: note: {note}"),
        }
    }
    Ok(report)
}

fn save_track_records(track: &Track, head: &Record, cache: &Cache) -> Vec<String> {
    // Writing is a side effect of the report; a failure is noted in it.
    let mut notes = Vec::new();
    let (saved, written) = match (track.record, track.record_out.as_deref()) {
        (true, Some(path)) => {
            let (saved, written) = cache.store_with_copy(head, path);
            (saved.map(|_| ()), written)
        }
        (true, None) => (cache.store(head).map(|_| ()), Ok(())),
        (false, Some(path)) => (Ok(()), head.write_to(path)),
        (false, None) => (Ok(()), Ok(())),
    };
    if let Err(reason) = saved {
        notes.push(format!("record not saved: {}", reason.report()));
    }
    if let Err(reason) = written {
        notes.push(format!("record not written: {}", reason.report()));
    }
    notes
}
