//! `mono-watch`: analyze one built executable, record it, and compare it
//! with the record of a base commit.
//!
//! Exit status: 0 on success, 2 when the executable cannot be analyzed
//! (the reason is one line on stderr), 64 on a usage error. A record or
//! JSON file that cannot be written is a note in the report, not a failure.

use std::path::PathBuf;
use std::process::ExitCode;

use mono_watch::{Baseline, Record, analyze_file, cache_path, compare, render, write_atomic};

const USAGE: &str = "usage: mono-watch [--help] [--version] --binary <path> --name <name> --triple <triple> --rustc <version> \
--build-conditions <text> --head <commit> --cache-dir <dir> [--base <commit>] [--no-record] \
[--top <n>] [--top-increase <n>] [--own-crates <a,b>] [--json-out <path>]";

struct Args {
    binary: PathBuf,
    name: String,
    triple: String,
    rustc: String,
    build_conditions: String,
    head: String,
    cache_dir: PathBuf,
    base: Option<String>,
    record: bool,
    top: usize,
    top_increase: usize,
    own_crates: Vec<String>,
    json_out: Option<PathBuf>,
}

/// What the command line asks for.
enum Request {
    Run(Box<Args>),
    Help,
    Version,
}

/// Options that take a value, without the leading `--`.
const VALUED: [&str; 12] = [
    "binary",
    "name",
    "triple",
    "rustc",
    "build-conditions",
    "head",
    "cache-dir",
    "base",
    "top",
    "top-increase",
    "own-crates",
    "json-out",
];
/// Options without a value.
const SWITCHES: [&str; 5] = ["--no-record", "--help", "-h", "--version", "-V"];

/// Whether `text` is exactly one of the option names.
fn is_option_name(text: &str) -> bool {
    SWITCHES.contains(&text)
        || text
            .strip_prefix("--")
            .is_some_and(|name| VALUED.contains(&name))
}

/// Reads the arguments in order. `--help` and `--version` count only where an
/// option is expected; in the place of a value every text is a value, and
/// only an exact option name there is refused, since it most likely means the
/// value was left out. A value may also be given as `--option=value`.
fn parse(mut raw: impl Iterator<Item = String>) -> Result<Request, String> {
    let mut values = std::collections::BTreeMap::new();
    let mut record = true;
    while let Some(arg) = raw.next() {
        match arg.as_str() {
            "--help" | "-h" => return Ok(Request::Help),
            "--version" | "-V" => return Ok(Request::Version),
            "--no-record" => {
                if !record {
                    return Err(format!("{arg} is given twice"));
                }
                record = false;
                continue;
            }
            _ => {}
        }
        let Some(option) = arg.strip_prefix("--") else {
            return Err(format!("unexpected argument {arg}"));
        };
        let (name, inline) = match option.split_once('=') {
            Some((name, value)) => (name, Some(value.to_owned())),
            None => (option, None),
        };
        if !VALUED.contains(&name) {
            return Err(format!("unknown option --{name}"));
        }
        let flag = format!("--{name}");
        let value = match inline {
            Some(value) => value,
            None => {
                let value = raw.next().ok_or_else(|| format!("{flag} needs a value"))?;
                if is_option_name(&value) {
                    return Err(format!("{flag} needs a value, not {value}"));
                }
                value
            }
        };
        if values.insert(name.to_owned(), value).is_some() {
            return Err(format!("{flag} is given twice"));
        }
    }
    parse_args(values, record).map(|args| Request::Run(Box::new(args)))
}

fn parse_args(
    mut values: std::collections::BTreeMap<String, String>,
    record: bool,
) -> Result<Args, String> {
    let mut take = |key: &str| values.remove(key);
    let required =
        |value: Option<String>, key: &str| value.ok_or_else(|| format!("--{key} is required"));
    let number = |value: Option<String>, default: usize| {
        value.map_or(Ok(default), |v| {
            v.parse().map_err(|_| format!("not a number: {v}"))
        })
    };
    let args = Args {
        binary: required(take("binary"), "binary")?.into(),
        name: required(take("name"), "name")?,
        triple: required(take("triple"), "triple")?,
        rustc: required(take("rustc"), "rustc")?,
        build_conditions: required(take("build-conditions"), "build-conditions")?,
        head: required(take("head"), "head")?,
        cache_dir: required(take("cache-dir"), "cache-dir")?.into(),
        base: take("base"),
        record,
        top: number(take("top"), 20)?,
        top_increase: number(take("top-increase"), 5)?,
        own_crates: take("own-crates")
            .map(|list| {
                list.split(',')
                    .filter(|c| !c.is_empty())
                    .map(|c| c.replace('-', "_"))
                    .collect()
            })
            .unwrap_or_default(),
        json_out: take("json-out").map(PathBuf::from),
    };
    if let Some(unknown) = values.keys().next() {
        return Err(format!("unknown option --{unknown}"));
    }
    Ok(args)
}

fn run(args: &Args) -> Result<String, String> {
    let head = Record {
        name: args.name.clone(),
        triple: args.triple.clone(),
        rustc: args.rustc.clone(),
        build_conditions: args.build_conditions.clone(),
        head: args.head.clone(),
        analysis: analyze_file(&args.binary)?,
    };
    let json = head.to_json_string();
    // Writing is a side effect of the report; a failure is noted in it.
    let mut notes = Vec::new();
    if args.record
        && let Err(reason) = write_atomic(&head.cache_path(&args.cache_dir), &json)
    {
        notes.push(format!("  note: record not saved: {reason}\n"));
    }
    if let Some(path) = &args.json_out
        && let Err(reason) = write_atomic(path, &json)
    {
        notes.push(format!("  note: JSON not written: {reason}\n"));
    }
    let loaded = args
        .base
        .as_deref()
        .map(|commit| (commit, load_base(&head, commit, &args.cache_dir)));
    let comparison = match &loaded {
        Some((_, Loaded::Found(base))) => Some(compare(&base.analysis, &head.analysis)),
        _ => None,
    };
    let baseline = match (&loaded, &comparison) {
        (None, _) => Baseline::NoMergeBase,
        (Some((commit, _)), Some(comparison)) => Baseline::Found { commit, comparison },
        (Some((commit, Loaded::Unreadable(reason))), None) => {
            Baseline::Unreadable { commit, reason }
        }
        (Some((commit, _)), None) => Baseline::Missing { commit },
    };
    let mut report = render(
        &head,
        baseline,
        args.top,
        args.top_increase,
        &args.own_crates,
    );
    report.extend(notes);
    Ok(report)
}

fn main() -> ExitCode {
    let args = match parse(std::env::args().skip(1)) {
        Ok(Request::Run(args)) => args,
        Ok(Request::Help) => {
            println!("{USAGE}");
            return ExitCode::SUCCESS;
        }
        Ok(Request::Version) => {
            println!("mono-watch {}", env!("CARGO_PKG_VERSION"));
            return ExitCode::SUCCESS;
        }
        Err(error) => {
            eprintln!("mono-watch: {error}\n{USAGE}");
            return ExitCode::from(64);
        }
    };
    match run(&args) {
        Ok(report) => {
            print!("{report}");
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("mono-watch: {}: {error}", args.name);
            ExitCode::from(2)
        }
    }
}

enum Loaded {
    Missing,
    Unreadable(String),
    Found(Record),
}

/// Reads the base commit's record under the head's conditions.
fn load_base(head: &Record, commit: &str, cache_dir: &std::path::Path) -> Loaded {
    let path = cache_path(
        cache_dir,
        &head.name,
        &head.triple,
        &head.rustc,
        &head.build_conditions,
        commit,
    );
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Loaded::Missing,
        Err(error) => return Loaded::Unreadable(error.to_string()),
    };
    match serde_json::from_str(&text)
        .map_err(|error| error.to_string())
        .and_then(|value| Record::from_json(&value))
    {
        Ok(record) => Loaded::Found(record),
        Err(reason) => Loaded::Unreadable(reason),
    }
}
