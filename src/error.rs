//! The one error type of the crate.

use std::fmt;
use std::path::PathBuf;

/// Why an executable or a record could not be read, or a record not written.
///
/// `Display` gives one line without a trailing period, the same text the
/// command line prints after `mono-watch: <name>: `.
#[derive(Debug)]
#[non_exhaustive]
pub enum Error {
    /// The file is not an object file that can be parsed, or a table in it
    /// is broken. Holds the whole reason.
    Parse(String),
    /// The file parsed but is not ELF, Mach-O or PE. Holds the format.
    UnsupportedFormat(String),
    /// The file has no text section. Holds the section name looked for.
    NoTextSection(String),
    /// The text section has no function symbol, for example after `strip`.
    /// Holds the section name.
    NoFunctionSymbols(String),
    /// The PDB of a Windows executable is missing, from another build, or
    /// lacks the debug information that names the copies. Holds the whole
    /// reason.
    Pdb(String),
    /// A file or directory could not be read or written.
    Io {
        operation: IoOperation,
        path: PathBuf,
        source: std::io::Error,
    },
    /// A record JSON is not a valid schema 1 record. Holds the whole reason.
    Record(String),
}

/// What was being done to the path of an [`Error::Io`].
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub enum IoOperation {
    Read,
    Write,
    CreateDirectory,
}

impl Error {
    pub(crate) fn io(
        operation: IoOperation,
        path: &std::path::Path,
        source: std::io::Error,
    ) -> Self {
        Self::Io {
            operation,
            path: path.to_owned(),
            source,
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Parse(reason) | Self::Pdb(reason) | Self::Record(reason) => f.write_str(reason),
            Self::UnsupportedFormat(format) => write!(f, "unsupported format {format}"),
            Self::NoTextSection(section) => write!(f, "no {section} section"),
            Self::NoFunctionSymbols(section) => {
                write!(f, "no function symbols in {section} (stripped executable?)")
            }
            Self::Io {
                operation,
                path,
                source,
            } => {
                let verb = match operation {
                    IoOperation::Read => "read",
                    IoOperation::Write => "write",
                    IoOperation::CreateDirectory => "create",
                };
                write!(f, "cannot {verb} {}: {source}", path.display())
            }
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io { source, .. } => Some(source),
            _ => None,
        }
    }
}
