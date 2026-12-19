//! The one error type of the crate.

use std::fmt;
use std::path::{Path, PathBuf};

/// Why an executable or a record could not be read, or a record not written.
///
/// Like [`std::io::Error`], the type is opaque: [`Error::kind`] says what
/// went wrong, [`Error::path`] which file it was about, and
/// [`std::error::Error::source`] gives the underlying error (from the file
/// system, the object parser, the PDB reader or the JSON parser) when there
/// is one. `Display` writes this error's own step only, in one line without
/// a trailing period; [`Error::report`] writes it with its sources, as the
/// command line prints it.
#[derive(Debug)]
pub struct Error {
    kind: ErrorKind,
    message: String,
    path: Option<PathBuf>,
    source: Option<Box<dyn std::error::Error + Send + Sync + 'static>>,
}

/// What kind of [`Error`] it is.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub enum ErrorKind {
    /// The file is not an object file that can be parsed, or a table in it
    /// is broken.
    Parse,
    /// The file parsed but is not ELF, Mach-O or PE.
    UnsupportedFormat,
    /// The file has no text section.
    NoTextSection,
    /// The text section has no function symbol, for example after `strip`.
    NoFunctionSymbols,
    /// The PDB of a Windows executable is missing, from another build, or
    /// lacks the debug information that names the copies.
    Pdb,
    /// A file or directory could not be read or written.
    Io,
    /// A record JSON is not a valid schema 1 record.
    Record,
    /// A filter is not a valid regular expression.
    InvalidFilter,
}

impl Error {
    pub(crate) fn new(kind: ErrorKind, message: impl Into<String>) -> Self {
        Self {
            kind,
            message: message.into(),
            path: None,
            source: None,
        }
    }

    pub(crate) fn with_source(
        mut self,
        source: impl std::error::Error + Send + Sync + 'static,
    ) -> Self {
        self.source = Some(Box::new(source));
        self
    }

    pub(crate) fn with_path(mut self, path: &Path) -> Self {
        self.path = Some(path.to_owned());
        self
    }

    /// `cannot <verb> <path>`, with the I/O error as the source.
    pub(crate) fn io(verb: &str, path: &Path, source: std::io::Error) -> Self {
        Self::new(ErrorKind::Io, format!("cannot {verb} {}", path.display()))
            .with_path(path)
            .with_source(source)
    }

    #[must_use]
    pub fn kind(&self) -> ErrorKind {
        self.kind
    }

    /// The file the error is about, when it is about one.
    #[must_use]
    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    /// This error and each of its sources, joined with `: ` in one line.
    #[must_use]
    pub fn report(&self) -> String {
        chain(self)
    }
}

/// `error` and each of its sources, joined with `: `.
pub(crate) fn chain(error: &dyn std::error::Error) -> String {
    let mut out = error.to_string();
    let mut next = error.source();
    while let Some(source) = next {
        out.push_str(": ");
        out.push_str(&source.to_string());
        next = source.source();
    }
    out
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        self.source
            .as_deref()
            .map(|source| source as &(dyn std::error::Error + 'static))
    }
}
