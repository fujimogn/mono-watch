//! The command line of the `mono-watch` executable: what each command takes
//! and how the arguments are read. Part of the executable, not the library.

use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString};
use std::path::PathBuf;

use mono_watch::{CrateAttribution, RenderOptions, Scope};

pub const USAGE: &str = "\
usage: mono-watch <command> [options]

commands:
  show <FILE>         the duplicated functions of one executable
  diff <OLD> <NEW>    what changed between two executables or records
  track <FILE> ...    record one executable and compare it with a base record

options of every command:
  -n, --top <N>             rows of duplicated functions (default 20, 0 for all)
      --top-increase <N>    rows of increases and crate changes (default 5, 0 for all)
      --own-crates <A,B>    crates counted as your own (`-` is read as `_`)
      --std-crates <A,B>    crates counted as std besides core, alloc and std
      --scope <LIST>        classes to list: own, std, other (default all)
      --filter <REGEX>      list only functions whose name matches (\\w, \\d
                            and \\s are ASCII only)
      --format <FORMAT>     text (default) or json
      --crate-attribution <MODE>
                            type (default): use the crate of the self type
                            trait: use the crate that defines the trait

  -h, --help                print the help of a command and exit
  -V, --version             print the version and exit

`mono-watch help <command>` shows the options of one command.

exit status: 0 success, 1 an input cannot be read or analyzed, 2 usage error";

pub const JSON_HELP: &str = "\
With --format json, groups[].bytes is the total across all copies.
JSON fields: https://github.com/fujimogn/mono-watch/blob/main/docs/reference.md#report-json-keys";

pub const SHOW_USAGE: &str = "\
usage: mono-watch show <FILE> [--pdb <PATH>] [options]

Shows the duplicated functions of one executable.

  <FILE>                    the executable (unstripped)
      --pdb <PATH>          the PDB of a Windows executable (default: the
                            path it names, then beside it)";

pub const DIFF_USAGE: &str = "\
usage: mono-watch diff <OLD> <NEW> [--pdb-old <PATH>] [--pdb-new <PATH>] [options]

Shows what changed from OLD to NEW. Each is an executable or a record JSON
written by `track` (--record-out, or a file in the cache directory).
Use - for one input to read its JSON record from stdin.

  <OLD> <NEW>               executables or record JSON files
      --pdb-old <PATH>      the PDB of OLD when it is a Windows executable
      --pdb-new <PATH>      the PDB of NEW when it is a Windows executable";

pub const TRACK_USAGE: &str = "\
usage: mono-watch track <FILE> --name <NAME> --triple <TRIPLE> --rustc <VERSION>
                        --build-conditions <TEXT> --commit <COMMIT> --cache-dir <DIR>
                        [--base <COMMIT>] [--no-record] [--record-out <PATH>]
                        [--pdb <PATH>] [options]

Records one executable for a commit and compares it with the record of the
base commit built under the same conditions.

  <FILE>                       the executable (unstripped)
      --name <NAME>            the name in the report and the record path
      --triple <TRIPLE>        the target triple
      --rustc <VERSION>        the rustc version; pass all of `rustc -V`
      --build-conditions <T>   anything else that changes code generation
                               (profile, RUSTFLAGS); may be empty
      --commit <COMMIT>        the commit the executable was built from
      --cache-dir <DIR>        where records are kept
      --base <COMMIT>          the commit whose record to compare with
      --no-record              skip the cache write; still honor --record-out
      --record-out <PATH>      also write the record JSON to PATH
      --pdb <PATH>             the PDB of a Windows executable

Exits with status 1 before saving any record if a cache or explicit output
matches the input executable or cannot be checked for a match. Other record
write failures produce a note.";

/// How the report is written.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Format {
    Text,
    Json,
}

/// The options every command takes.
#[derive(Debug)]
pub struct Display {
    pub format: Format,
    pub options: RenderOptions,
}

#[derive(Debug)]
pub struct Show {
    pub file: PathBuf,
    pub pdb: Option<PathBuf>,
    pub display: Display,
}

#[derive(Debug)]
pub struct Diff {
    pub old: PathBuf,
    pub new: PathBuf,
    pub pdb_old: Option<PathBuf>,
    pub pdb_new: Option<PathBuf>,
    pub display: Display,
}

#[derive(Debug)]
pub struct Track {
    pub file: PathBuf,
    pub name: String,
    pub triple: String,
    pub rustc: String,
    pub build_conditions: String,
    pub commit: String,
    pub cache_dir: PathBuf,
    pub base: Option<String>,
    pub record: bool,
    pub record_out: Option<PathBuf>,
    pub pdb: Option<PathBuf>,
    pub display: Display,
}

#[derive(Debug)]
pub enum Request {
    Show(Show),
    Diff(Diff),
    Track(Box<Track>),
    /// Print this text on stdout and exit 0.
    Help(&'static str),
    Version,
}

/// A usage error, with its one-line reason.
#[derive(Debug)]
pub struct UsageError {
    pub reason: String,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ValueKind {
    Switch,
    Text,
    NonemptyText,
    Path,
}

/// One option and the kind of value it accepts.
struct Opt {
    long: &'static str,
    short: Option<&'static str>,
    kind: ValueKind,
}

const fn option(long: &'static str, kind: ValueKind) -> Opt {
    Opt {
        long,
        short: None,
        kind,
    }
}

/// The options of every command.
const DISPLAY: [Opt; 8] = [
    Opt {
        long: "top",
        short: Some("-n"),
        kind: ValueKind::Text,
    },
    option("top-increase", ValueKind::Text),
    option("own-crates", ValueKind::Text),
    option("std-crates", ValueKind::Text),
    option("scope", ValueKind::Text),
    option("filter", ValueKind::Text),
    option("format", ValueKind::Text),
    option("crate-attribution", ValueKind::Text),
];
/// `--help` and `--version` count only where an option is expected.
const HELP: [&str; 4] = ["--help", "-h", "--version", "-V"];

const SHOW: [Opt; 1] = [option("pdb", ValueKind::Path)];
const DIFF: [Opt; 2] = [
    option("pdb-old", ValueKind::Path),
    option("pdb-new", ValueKind::Path),
];
const TRACK: [Opt; 10] = [
    option("name", ValueKind::NonemptyText),
    option("triple", ValueKind::Text),
    option("rustc", ValueKind::Text),
    option("build-conditions", ValueKind::Text),
    option("commit", ValueKind::NonemptyText),
    option("cache-dir", ValueKind::Path),
    option("base", ValueKind::NonemptyText),
    option("no-record", ValueKind::Switch),
    option("record-out", ValueKind::Path),
    option("pdb", ValueKind::Path),
];

/// Parsed option values stay in native form until positional checks pass.
struct Parsed {
    positional: Vec<OsString>,
    text: BTreeMap<&'static str, OsString>,
    paths: BTreeMap<&'static str, PathBuf>,
}

/// What [`read`] found.
enum Read {
    Parsed(Parsed),
    Help,
    Version,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Command {
    Show,
    Diff,
    Track,
}

const COMMAND_LIST: &str = "show, diff or track";

impl Command {
    fn named(name: &str) -> Result<Self, UsageError> {
        match name {
            "show" => Ok(Self::Show),
            "diff" => Ok(Self::Diff),
            "track" => Ok(Self::Track),
            other => Err(usage_error(format!(
                "unknown command {other} (expected {COMMAND_LIST})"
            ))),
        }
    }

    fn options(self) -> &'static [Opt] {
        match self {
            Self::Show => &SHOW,
            Self::Diff => &DIFF,
            Self::Track => &TRACK,
        }
    }

    fn usage(self) -> &'static str {
        match self {
            Self::Show => SHOW_USAGE,
            Self::Diff => DIFF_USAGE,
            Self::Track => TRACK_USAGE,
        }
    }

    fn files(self) -> (usize, &'static str) {
        match self {
            Self::Show | Self::Track => (1, "<FILE>"),
            Self::Diff => (2, "<OLD> <NEW>"),
        }
    }
}

fn usage_error(reason: String) -> UsageError {
    UsageError { reason }
}

/// Reads the whole command line (without the program name).
pub fn parse(mut raw: impl Iterator<Item = OsString>) -> Result<Request, UsageError> {
    let Some(name) = raw.next() else {
        return Err(usage_error("no command given".to_owned()));
    };
    let name = name.to_string_lossy();
    let command = match name.as_ref() {
        "--help" | "-h" => return Ok(Request::Help(USAGE)),
        "help" => {
            let usage = raw.next().map_or(Ok(USAGE), |name| {
                Command::named(&name.to_string_lossy()).map(Command::usage)
            })?;
            return Ok(Request::Help(usage));
        }
        "--version" | "-V" => return Ok(Request::Version),
        other if other.starts_with('-') => {
            return Err(usage_error(format!(
                "expected a command ({COMMAND_LIST}), not {other}; the 0.1 options moved to `mono-watch track <FILE>`"
            )));
        }
        _ => Command::named(&name)?,
    };
    let parsed = match read(raw, command.options()).map_err(usage_error)? {
        Read::Parsed(parsed) => parsed,
        Read::Help => return Ok(Request::Help(command.usage())),
        Read::Version => return Ok(Request::Version),
    };
    let (count, files) = command.files();
    if parsed.positional.len() != count {
        return Err(usage_error(format!(
            "{name} takes {files} ({} given)",
            parsed.positional.len()
        )));
    }
    if command == Command::Diff && parsed.positional.iter().all(|path| path == "-") {
        return Err(usage_error(
            "diff can read only one record from stdin".to_owned(),
        ));
    }
    build_request(command, parsed)
}

fn build_request(command: Command, parsed: Parsed) -> Result<Request, UsageError> {
    let mut files = parsed.positional.into_iter().map(PathBuf::from);
    let first = files.next().expect("file count checked");
    let mut values = parsed
        .text
        .into_iter()
        .map(|(key, value)| {
            value
                .into_string()
                .map(|value| (key, value))
                .map_err(|_| usage_error(format!("--{key} must be valid UTF-8")))
        })
        .collect::<Result<BTreeMap<_, _>, _>>()?;
    let display = display(&mut values).map_err(usage_error)?;
    let mut paths = parsed.paths;
    match command {
        Command::Show => Ok(Request::Show(Show {
            file: first,
            pdb: paths.remove("pdb"),
            display,
        })),
        Command::Diff => Ok(Request::Diff(Diff {
            old: first,
            new: files.next().expect("file count checked"),
            pdb_old: paths.remove("pdb-old"),
            pdb_new: paths.remove("pdb-new"),
            display,
        })),
        Command::Track => build_track(first, values, paths, display),
    }
}

fn build_track(
    file: PathBuf,
    mut values: BTreeMap<&'static str, String>,
    mut paths: BTreeMap<&'static str, PathBuf>,
    display: Display,
) -> Result<Request, UsageError> {
    let mut required = |name| {
        values
            .remove(name)
            .ok_or_else(|| usage_error(format!("--{name} is required")))
    };
    Ok(Request::Track(Box::new(Track {
        file,
        name: required("name")?,
        triple: required("triple")?,
        rustc: required("rustc")?,
        build_conditions: required("build-conditions")?,
        commit: required("commit")?,
        cache_dir: paths
            .remove("cache-dir")
            .ok_or_else(|| usage_error("--cache-dir is required".to_owned()))?,
        base: values.remove("base"),
        record: values.remove("no-record").is_none(),
        record_out: paths.remove("record-out"),
        pdb: paths.remove("pdb"),
        display,
    })))
}

/// Takes the options every command has out of `values`.
fn display(values: &mut BTreeMap<&'static str, String>) -> Result<Display, String> {
    let number = |value: Option<String>, default: usize| {
        value.map_or(Ok(default), |v| {
            v.parse().map_err(|_| format!("not a number: {v}"))
        })
    };
    let list = |value: Option<String>| -> Vec<String> {
        value
            .map(|list| {
                list.split(',')
                    .filter(|c| !c.is_empty())
                    .map(str::to_owned)
                    .collect()
            })
            .unwrap_or_default()
    };
    let format = match values.remove("format").as_deref() {
        None | Some("text") => Format::Text,
        Some("json") => Format::Json,
        Some(other) => return Err(format!("--format is text or json, not {other}")),
    };
    let mut options = RenderOptions::default();
    options.crate_attribution = match values.remove("crate-attribution").as_deref() {
        None => None,
        Some("type") => Some(CrateAttribution::Type),
        Some("trait") => Some(CrateAttribution::Trait),
        Some(other) => return Err(format!("--crate-attribution is type or trait, not {other}")),
    };
    options.top = number(values.remove("top"), options.top)?;
    options.top_increase = number(values.remove("top-increase"), options.top_increase)?;
    options.own_crates = list(values.remove("own-crates"));
    options.std_crates = list(values.remove("std-crates"));
    if let Some(given) = values.remove("scope") {
        let mut scope = Scope::none();
        for name in given.split(',').filter(|n| !n.is_empty()) {
            match name {
                "own" => scope.own = true,
                "std" => scope.std = true,
                "other" => scope.other = true,
                other => {
                    return Err(format!("--scope takes own, std and other, not {other}"));
                }
            }
        }
        if scope == Scope::none() {
            return Err("--scope needs at least one of own, std and other".to_owned());
        }
        options.scope = scope;
    }
    if let Some(pattern) = values.remove("filter") {
        options
            .set_filter(&pattern)
            .map_err(|error| error.report())?;
    }
    Ok(Display { format, options })
}

/// Reads the arguments after the command in order, up to `--help` or
/// `--version`. A value may follow its option or be joined with `=`. In the
/// place of a value every text is a value, and only an exact option name is
/// refused, since it most likely means the value was left out. After `--`
/// every argument is positional.
fn read(mut raw: impl Iterator<Item = OsString>, options: &[Opt]) -> Result<Read, String> {
    let all = || options.iter().chain(DISPLAY.iter());
    let find = |arg: &str| -> Option<&Opt> {
        all().find(|opt| arg.strip_prefix("--") == Some(opt.long) || opt.short == Some(arg))
    };
    let is_option_name = |text: &OsStr| {
        text.to_str()
            .is_some_and(|text| HELP.contains(&text) || find(text).is_some())
    };
    let mut parsed = Parsed {
        positional: Vec::new(),
        text: BTreeMap::new(),
        paths: BTreeMap::new(),
    };
    let mut only_positional = false;
    while let Some(arg) = raw.next() {
        if only_positional || arg == "-" || !arg.as_encoded_bytes().starts_with(b"-") {
            parsed.positional.push(arg);
            continue;
        }
        match arg.to_str() {
            Some("--") => {
                only_positional = true;
                continue;
            }
            Some("--help" | "-h") => return Ok(Read::Help),
            Some("--version" | "-V") => return Ok(Read::Version),
            _ => {}
        }
        // `--name=value`, and a short option with its value attached (`-n5`).
        let bytes = arg.as_encoded_bytes();
        let (name, inline) = match bytes.iter().position(|&byte| byte == b'=') {
            Some(at) => (&bytes[..at], Some(at + 1)),
            None if !bytes.starts_with(b"--") && bytes.len() > 2 && bytes[1].is_ascii() => {
                (&bytes[..2], Some(2))
            }
            None => (bytes, None),
        };
        let opt = std::str::from_utf8(name)
            .ok()
            .and_then(find)
            .ok_or_else(|| format!("unknown option {}", String::from_utf8_lossy(name)))?;
        let flag = format!("--{}", opt.long);
        let value = if opt.kind != ValueKind::Switch {
            match inline {
                Some(at) => inline_value(&arg, at),
                None => {
                    let value = raw.next().ok_or_else(|| format!("{flag} needs a value"))?;
                    if is_option_name(&value) {
                        return Err(format!(
                            "{flag} needs a value, not {}",
                            value.to_string_lossy()
                        ));
                    }
                    value
                }
            }
        } else if inline.is_some() {
            return Err(format!("{flag} takes no value"));
        } else {
            OsString::new()
        };
        if opt.kind == ValueKind::NonemptyText && value.is_empty() {
            return Err(format!("{flag} must not be empty"));
        }
        let seen = if opt.kind == ValueKind::Path {
            parsed
                .paths
                .insert(opt.long, PathBuf::from(value))
                .is_some()
        } else {
            parsed.text.insert(opt.long, value).is_some()
        };
        if seen {
            return Err(format!("{flag} is given twice"));
        }
    }
    Ok(Read::Parsed(parsed))
}

// The option prefix is recognized ASCII. On Rust 1.89, OsStr slicing is
// still unstable, so keep non-UTF-8 inline path values in the native encoding.
fn inline_value(arg: &OsStr, at: usize) -> OsString {
    if let Some(text) = arg.to_str() {
        return text[at..].into();
    }
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt as _;
        OsStr::from_bytes(&arg.as_encoded_bytes()[at..]).to_owned()
    }
    #[cfg(windows)]
    {
        use std::os::windows::ffi::{OsStrExt as _, OsStringExt as _};
        OsString::from_wide(&arg.encode_wide().skip(at).collect::<Vec<_>>())
    }
    #[cfg(not(any(unix, windows)))]
    {
        arg.to_string_lossy()[at..].into()
    }
}

#[cfg(test)]
mod tests;
