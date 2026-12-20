//! The command line of the `mono-watch` executable: what each command takes
//! and how the arguments are read. Part of the executable, not the library.

use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString};
use std::path::PathBuf;

use mono_watch::{RenderOptions, Scope};

pub const USAGE: &str = "\
usage: mono-watch <command> [options]

commands:
  show <FILE>         the duplicated functions of one executable
  diff <OLD> <NEW>    what changed between two executables or records
  track <FILE> ...    record one executable and compare it with a base record

options of every command:
  -n, --top <N>             rows of duplicated functions (default 20, 0 for all)
      --top-increase <N>    rows of increases (default 5, 0 for all)
      --own-crates <A,B>    crates counted as your own (`-` is read as `_`)
      --std-crates <A,B>    crates counted as std besides core, alloc and std
      --scope <LIST>        classes to list: own, std, other (default all)
      --filter <REGEX>      list only functions whose name matches (\\w, \\d
                            and \\s are ASCII only)
      --format <FORMAT>     text (default) or json

  -h, --help                print the help of a command and exit
  -V, --version             print the version and exit

`mono-watch help <command>` shows the options of one command.

exit status: 0 success, 1 an input cannot be read or analyzed, 2 usage error";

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
      --no-record              do not save the record
      --record-out <PATH>      also write the record JSON to PATH
      --pdb <PATH>             the PDB of a Windows executable";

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

/// One option: its long name without `--`, an optional short form, and
/// whether it takes a value.
struct Opt {
    long: &'static str,
    short: Option<&'static str>,
    valued: bool,
}

const fn valued(long: &'static str) -> Opt {
    Opt {
        long,
        short: None,
        valued: true,
    }
}

const fn switch(long: &'static str) -> Opt {
    Opt {
        long,
        short: None,
        valued: false,
    }
}

/// The options of every command.
const DISPLAY: [Opt; 7] = [
    Opt {
        long: "top",
        short: Some("-n"),
        valued: true,
    },
    valued("top-increase"),
    valued("own-crates"),
    valued("std-crates"),
    valued("scope"),
    valued("filter"),
    valued("format"),
];
/// `--help` and `--version` count only where an option is expected.
const HELP: [&str; 4] = ["--help", "-h", "--version", "-V"];

const SHOW: [Opt; 1] = [valued("pdb")];
const DIFF: [Opt; 2] = [valued("pdb-old"), valued("pdb-new")];
const TRACK: [Opt; 10] = [
    valued("name"),
    valued("triple"),
    valued("rustc"),
    valued("build-conditions"),
    valued("commit"),
    valued("cache-dir"),
    valued("base"),
    switch("no-record"),
    valued("record-out"),
    valued("pdb"),
];

/// The arguments of one command after reading: positional values in order,
/// and option values by long name (empty for a switch).
struct Parsed {
    positional: Vec<OsString>,
    values: BTreeMap<&'static str, OsString>,
}

/// What [`read`] found.
enum Read {
    Parsed(Parsed),
    Help,
    Version,
}

/// Reads the whole command line (without the program name).
pub fn parse(mut raw: impl Iterator<Item = OsString>) -> Result<Request, UsageError> {
    let usage_error = |reason: String| UsageError { reason };
    let Some(command) = raw.next() else {
        return Err(usage_error("no command given".to_owned()));
    };
    let command = command.to_string_lossy();
    let (options, usage, positional): (&[Opt], &'static str, &[&str]) = match command.as_ref() {
        "--help" | "-h" => return Ok(Request::Help(USAGE)),
        "help" => {
            return match raw.next().as_deref().map(OsStr::to_string_lossy).as_deref() {
                None => Ok(Request::Help(USAGE)),
                Some("show") => Ok(Request::Help(SHOW_USAGE)),
                Some("diff") => Ok(Request::Help(DIFF_USAGE)),
                Some("track") => Ok(Request::Help(TRACK_USAGE)),
                Some(other) => Err(usage_error(format!(
                    "unknown command {other} (expected show, diff or track)"
                ))),
            };
        }
        "--version" | "-V" => return Ok(Request::Version),
        "show" => (&SHOW, SHOW_USAGE, &["<FILE>"][..]),
        "diff" => (&DIFF, DIFF_USAGE, &["<OLD>", "<NEW>"][..]),
        "track" => (&TRACK, TRACK_USAGE, &["<FILE>"][..]),
        other if other.starts_with('-') => {
            return Err(usage_error(format!(
                "expected a command (show, diff or track), not {other}; the 0.1 options moved to `mono-watch track <FILE>`"
            )));
        }
        other => {
            return Err(usage_error(format!(
                "unknown command {other} (expected show, diff or track)"
            )));
        }
    };
    let fail = |reason: String| UsageError { reason };
    let mut parsed = match read(raw, options).map_err(fail)? {
        Read::Parsed(parsed) => parsed,
        Read::Help => return Ok(Request::Help(usage)),
        Read::Version => return Ok(Request::Version),
    };
    if parsed.positional.len() != positional.len() {
        return Err(fail(format!(
            "{command} takes {} ({} given)",
            positional.join(" "),
            parsed.positional.len()
        )));
    }
    if command == "diff" && parsed.positional.iter().all(|path| path == "-") {
        return Err(fail("diff can read only one record from stdin".to_owned()));
    }
    let mut path = |key| parsed.values.remove(key).map(PathBuf::from);
    let (pdb, pdb_old, pdb_new) = (path("pdb"), path("pdb-old"), path("pdb-new"));
    let (cache_dir, record_out) = (path("cache-dir"), path("record-out"));
    let mut files = parsed.positional.into_iter().map(PathBuf::from);
    let mut file = || files.next().expect("counted above");
    let mut values = parsed
        .values
        .into_iter()
        .map(|(key, value)| {
            value
                .into_string()
                .map(|value| (key, value))
                .map_err(|_| fail(format!("--{key} must be valid UTF-8")))
        })
        .collect::<Result<BTreeMap<_, _>, _>>()?;
    let display = display(&mut values).map_err(fail)?;
    let mut take = |key: &str| values.remove(key);
    Ok(match command.as_ref() {
        "show" => Request::Show(Show {
            file: file(),
            pdb,
            display,
        }),
        "diff" => Request::Diff(Diff {
            old: file(),
            new: file(),
            pdb_old,
            pdb_new,
            display,
        }),
        _ => {
            let required = |value: Option<String>, key: &str| {
                value.ok_or_else(|| fail(format!("--{key} is required")))
            };
            Request::Track(Box::new(Track {
                file: file(),
                name: required(take("name"), "name")?,
                triple: required(take("triple"), "triple")?,
                rustc: required(take("rustc"), "rustc")?,
                build_conditions: required(take("build-conditions"), "build-conditions")?,
                commit: required(take("commit"), "commit")?,
                cache_dir: cache_dir.ok_or_else(|| fail("--cache-dir is required".to_owned()))?,
                base: take("base"),
                record: take("no-record").is_none(),
                record_out,
                pdb,
                display,
            }))
        }
    })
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
        values: BTreeMap::new(),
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
        let value = if opt.valued {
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
        if matches!(opt.long, "name" | "commit" | "base") && value.is_empty() {
            return Err(format!("{flag} must not be empty"));
        }
        if parsed.values.insert(opt.long, value).is_some() {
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
