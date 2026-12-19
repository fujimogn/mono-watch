//! `mono-watch`: analyze one built executable, record it, and compare it
//! with the record of a base commit.
//!
//! Exit status: 0 on success, 2 when the executable cannot be analyzed
//! (the reason is one line on stderr), 64 on a usage error. A record or
//! JSON file that cannot be written is a note in the report, not a failure.

use std::path::PathBuf;
use std::process::ExitCode;

use mono_watch::{Baseline, Record, analyze, cache_path, compare, render, write_atomic};

const USAGE: &str = "usage: mono-watch --binary <path> --name <name> --triple <triple> --rustc <version> \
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

fn parse(mut raw: impl Iterator<Item = String>) -> Result<Args, String> {
    let mut values = std::collections::BTreeMap::new();
    let mut record = true;
    while let Some(flag) = raw.next() {
        if flag == "--no-record" {
            record = false;
            continue;
        }
        let Some(name) = flag.strip_prefix("--") else {
            return Err(format!("unexpected argument {flag}"));
        };
        let value = raw.next().ok_or_else(|| format!("{flag} needs a value"))?;
        values.insert(name.to_owned(), value);
    }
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
    let data = std::fs::read(&args.binary)
        .map_err(|e| format!("cannot read {}: {e}", args.binary.display()))?;
    let head = Record {
        name: args.name.clone(),
        triple: args.triple.clone(),
        rustc: args.rustc.clone(),
        build_conditions: args.build_conditions.clone(),
        head: args.head.clone(),
        analysis: analyze(&data)?,
    };
    let json = serde_json::to_string(&head.to_json()).map_err(|e| e.to_string())?;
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
        Ok(args) => args,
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
