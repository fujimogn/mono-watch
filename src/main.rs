//! `mono-watch`: show the duplicated functions of one executable, the
//! difference between two, or record one per commit and compare it with a
//! base record.
//!
//! Exit status, as Cargo and clap use them: 0 on success, 1 when an input
//! cannot be read or analyzed or a record output conflicts with the input
//! executable or cannot be checked, and 2 on usage errors. Errors go to
//! stderr (a usage error adds a pointer to `--help`). Other record write
//! failures are reported as notes.

use std::io::{self, BufRead as _, Read as _, Write as _};
use std::path::Path;
use std::process::ExitCode;

use mono_watch::{
    Analysis, Base, BaseSource, Cache, Comparison, Conditions, DetectedRustc, Error, Lookup,
    MeasuredBase, ReadOptions, Record, analyze_file, analyze_file_with_compiler,
    render_json_with_compiler, render_text,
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
        Request::Help(text) => Ok(format!("{text}\n\n{}\n", cli::JSON_HELP)),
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
fn render(
    head: &Record,
    base: Base<'_>,
    display: &Display,
    compiler: Option<&DetectedRustc>,
) -> String {
    match display.format {
        Format::Text => render_text(head, base, &display.options),
        Format::Json => render_json_with_compiler(head, base, &display.options, compiler),
    }
}

fn analyze_for_report(
    path: &Path,
    pdb: Option<&Path>,
    format: Format,
) -> Result<(Analysis, Option<DetectedRustc>), Error> {
    let mut options = ReadOptions::default();
    options.pdb = pdb.map(Path::to_owned);
    match format {
        Format::Text => analyze_file(path, &options).map(|analysis| (analysis, None)),
        Format::Json => analyze_file_with_compiler(path, &options),
    }
}

struct ReportInput {
    record: Record,
    source: BaseSource,
    compiler: Option<DetectedRustc>,
}

/// An executable as a record without conditions, named by its file name.
fn executable(path: &Path, pdb: Option<&Path>, format: Format) -> Result<ReportInput, Failure> {
    let (analysis, compiler) =
        analyze_for_report(path, pdb, format).map_err(|e| failure(path, &e))?;
    let name = path.file_name().map_or_else(
        || path.display().to_string(),
        |n| n.to_string_lossy().into_owned(),
    );
    Ok(ReportInput {
        record: Record::new(Conditions::new(name, "", "", ""), "", analysis),
        source: BaseSource::Executable,
        compiler,
    })
}

fn failure(path: &Path, error: &Error) -> Failure {
    (path.display().to_string(), error.report())
}

/// A record JSON or an executable. Open a record source just once, including
/// when it is a pipe. A literal "-" reads a record from standard input.
fn record_or_executable(
    path: &Path,
    pdb: Option<&Path>,
    format: Format,
) -> Result<ReportInput, Failure> {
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
                Some(_) => return executable(path, pdb, format),
                None if bytes.is_empty() => return executable(path, pdb, format),
                None => {
                    let consumed = bytes.len();
                    input.consume(consumed);
                }
            }
        }
        input.read_to_string(&mut text).map_err(io)?;
    }
    Record::from_json_str(&text)
        .map(|record| ReportInput {
            record,
            source: BaseSource::Record,
            compiler: None,
        })
        .map_err(|e| failure(path, &e))
}

fn run_show(show: &Show) -> Result<String, Failure> {
    let head = executable(&show.file, show.pdb.as_deref(), show.display.format)?;
    Ok(render(
        &head.record,
        Base::NotGiven,
        &show.display,
        head.compiler.as_ref(),
    ))
}

/// A legacy symbol can omit the ordinal that a v0 symbol records.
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

fn note_closure_keys(comparison: Option<&Comparison>) {
    if comparison.is_some_and(closure_keys_differ) {
        eprintln!(
            "mono-watch: note: closure keys differ in numbering; legacy Rust symbols may omit ordinals. Compare closure groups only when both inputs use comparable symbol names"
        );
    }
}

fn run_diff(diff: &Diff) -> Result<String, Failure> {
    let old = record_or_executable(&diff.old, diff.pdb_old.as_deref(), Format::Text)?;
    let new = record_or_executable(&diff.new, diff.pdb_new.as_deref(), diff.display.format)?;
    let measured = MeasuredBase::new(&old.record, &new.record);
    note_closure_keys(measured.comparison());
    let base = Base::Measured {
        base: &measured,
        source: old.source,
        path: Some(diff.old.as_path()),
    };
    Ok(render(
        &new.record,
        base,
        &diff.display,
        new.compiler.as_ref(),
    ))
}

fn run_track(track: &Track) -> Result<String, Failure> {
    let conditions = Conditions::new(
        &track.name,
        &track.triple,
        &track.rustc,
        &track.build_conditions,
    );
    let (analysis, compiler) =
        analyze_for_report(&track.file, track.pdb.as_deref(), track.display.format)
            .map_err(|e| (track.name.clone(), e.report()))?;
    let head = Record::new(conditions, &track.commit, analysis);
    let cache = Cache::new(&track.cache_dir);
    let cached_output = track
        .record
        .then(|| cache.record_path(&head.conditions, &head.commit));
    for output in cached_output
        .as_deref()
        .into_iter()
        .chain(track.record_out.as_deref())
    {
        let same_file = record_targets_input(&track.file, output).map_err(|error| {
            (
                track.name.clone(),
                format!("cannot check record output {}: {error}", output.display()),
            )
        })?;
        if same_file {
            return Err((
                track.name.clone(),
                format!("record output {} is the input executable", output.display()),
            ));
        }
    }
    let loaded = track
        .base
        .as_deref()
        .map(|commit| (commit, cache.load(&head.conditions, commit)));
    let notes = save_track_records(track, &head, &cache);
    let measured;
    let base = match &loaded {
        None => Base::NotGiven,
        Some((_, Lookup::Found(base))) => {
            measured = MeasuredBase::new(base, &head);
            note_closure_keys(measured.comparison());
            Base::Measured {
                base: &measured,
                source: BaseSource::Record,
                path: None,
            }
        }
        Some((commit, Lookup::Unreadable { error, .. })) => Base::Unreadable { commit, error },
        Some((commit, _)) => Base::Missing { commit },
    };
    let mut report = render(&head, base, &track.display, compiler.as_ref());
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

fn record_targets_input(input: &Path, output: &Path) -> io::Result<bool> {
    #[cfg(unix)]
    let identity = |path: &Path| {
        use std::os::unix::fs::MetadataExt as _;
        std::fs::metadata(path).map(|file| (file.dev(), file.ino()))
    };
    #[cfg(not(unix))]
    let identity = |path: &Path| std::fs::canonicalize(path);

    let input = identity(input)?;
    match identity(output) {
        Ok(output) => Ok(input == output),
        Err(error)
            if matches!(
                error.kind(),
                io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
            ) =>
        {
            Ok(false)
        }
        Err(error) => Err(error),
    }
}

#[cfg(test)]
#[test]
fn input_lookup_errors_are_never_treated_as_missing_output() {
    use std::time::{SystemTime, UNIX_EPOCH};

    let existing = Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml");
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let missing =
        std::env::temp_dir().join(format!("mono-watch-missing-{}-{stamp}", std::process::id()));
    let not_directory = existing.join("record.json");
    for path in [&missing, &not_directory] {
        assert!(!record_targets_input(&existing, path).unwrap());
        for output in [&existing, path] {
            let error = record_targets_input(path, output)
                .expect_err("input lookup failure was accepted as a different file");
            assert!(matches!(
                error.kind(),
                io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
            ));
        }
    }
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
