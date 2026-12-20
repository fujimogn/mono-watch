//! The recorded result of one executable and the directory that keeps it.

use std::io::Write as _;
use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::analysis::{Analysis, Group};
use crate::error::{Error, ErrorKind};
use crate::json::Out;

const LEGACY_SCHEMA: u64 = 1;
const SCHEMA: u64 = 2;
const GROUPING_RULES: u64 = 1;

/// What an executable was built under. The cache matches all four fields.
#[derive(Clone, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub struct Conditions {
    /// The name of the executable in the report and the record path.
    pub name: String,
    pub triple: String,
    /// The `rustc` version, best the whole `rustc -V` line, so two nightlies
    /// of one version are told apart.
    pub rustc: String,
    /// Free text that names everything else that changes code generation
    /// (profile, features, rustflags, target CPU). Its hash is part of the
    /// record path, so builds with different settings have separate cache entries.
    pub build_conditions: String,
}

impl Conditions {
    #[must_use]
    pub fn new(
        name: impl Into<String>,
        triple: impl Into<String>,
        rustc: impl Into<String>,
        build_conditions: impl Into<String>,
    ) -> Self {
        Self {
            name: name.into(),
            triple: triple.into(),
            rustc: rustc.into(),
            build_conditions: build_conditions.into(),
        }
    }

    /// FNV-1a 64 of the build conditions as 16 hex digits, the same on every
    /// Rust version.
    #[must_use]
    pub fn build_key(&self) -> String {
        build_key(&self.build_conditions)
    }
}

/// One analysis with the conditions and the commit it was built from.
#[derive(Clone, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub struct Record {
    pub conditions: Conditions,
    /// The commit (or any other label) the executable was built from.
    pub commit: String,
    pub analysis: Analysis,
    grouping_rules: Option<u64>,
}

impl Record {
    #[must_use]
    pub fn new(conditions: Conditions, commit: impl Into<String>, analysis: Analysis) -> Self {
        Self {
            conditions,
            commit: commit.into(),
            analysis,
            grouping_rules: None,
        }
    }

    /// Marks an analysis produced by this version of mono-watch as using
    /// its current grouping rules. Caller-created analyses start with
    /// unknown rules.
    #[must_use]
    pub fn with_current_grouping_rules(mut self) -> Self {
        self.grouping_rules = Some(GROUPING_RULES);
        self
    }

    /// The stored grouping revision, if the producer recorded it.
    #[must_use]
    pub fn grouping_rules(&self) -> Option<u64> {
        self.grouping_rules
    }

    /// The record as a `serde_json::Value`, the form 0.1 wrote through.
    #[cfg(test)]
    pub(crate) fn to_json(&self) -> Value {
        let a = &self.analysis;
        let c = &self.conditions;
        serde_json::json!({
            "schema": LEGACY_SCHEMA,
            "name": c.name,
            "triple": c.triple,
            "rustc": c.rustc,
            "build_conditions": c.build_conditions,
            "build_key": c.build_key(),
            "head": self.commit,
            "section": a.section,
            "text_bytes": a.text_bytes,
            "file_bytes": a.file_bytes,
            "counted_bytes": a.counted_bytes,
            "groups": a.groups.iter().map(|g| serde_json::json!({
                "key": g.key, "crate": g.crate_name, "copies": g.copies, "bytes": g.bytes,
            })).collect::<Vec<_>>(),
        })
    }

    /// The record JSON. Records with known grouping rules use schema 2.
    /// Unversioned records retain the schema 1 representation.
    ///
    /// Written directly, without building a `Value` per group; strings go
    /// through `serde_json`'s own escaping.
    #[must_use]
    pub fn to_json_string(&self) -> String {
        let a = &self.analysis;
        let c = &self.conditions;
        let mut out = Out::with_capacity(256 + 96 * a.groups.len());
        out.raw("{");
        out.text("build_conditions", &c.build_conditions);
        out.text("build_key", &c.build_key());
        out.number("counted_bytes", a.counted_bytes);
        out.number("file_bytes", a.file_bytes);
        out.open("groups", "[");
        for group in &a.groups {
            out.element();
            out.number("bytes", group.bytes);
            out.number("copies", group.copies);
            out.text("crate", &group.crate_name);
            out.text("key", &group.key);
            out.raw("}");
        }
        out.raw("]");
        if let Some(rules) = self.grouping_rules {
            out.number("grouping_rules", rules);
        }
        out.text("head", &self.commit);
        out.text("name", &c.name);
        out.text("rustc", &c.rustc);
        out.number(
            "schema",
            if self.grouping_rules.is_some() {
                SCHEMA
            } else {
                LEGACY_SCHEMA
            },
        );
        out.text("section", &a.section);
        out.number("text_bytes", a.text_bytes);
        out.text("triple", &c.triple);
        out.raw("}");
        out.finish()
    }

    /// Writes the record JSON to `path` through a file beside it and a
    /// rename, so a reader never sees half a record. Missing directories are
    /// created.
    ///
    /// # Errors
    /// An [`ErrorKind::Io`] error when the directory or the file cannot be
    /// written.
    pub fn write_to(&self, path: &Path) -> Result<(), Error> {
        write_atomic(path, &self.to_json_string())
    }

    /// Serializes once and writes the same record to each path atomically.
    /// Each destination is attempted independently, and its result is
    /// returned in input order.
    #[must_use]
    pub fn write_to_paths<const N: usize>(&self, paths: [&Path; N]) -> [Result<(), Error>; N] {
        let text = self.to_json_string();
        paths.map(|path| write_atomic(path, &text))
    }

    /// Reads a schema 1 or schema 2 record.
    ///
    /// # Errors
    /// An [`ErrorKind::Record`] error when the text is not JSON or not a valid
    /// record.
    pub fn from_json_str(text: &str) -> Result<Self, Error> {
        let value: Value = serde_json::from_str(text).map_err(|error| {
            Error::new(ErrorKind::Record, "record is not valid JSON").with_source(error)
        })?;
        Self::from_json(value).map_err(|reason| Error::new(ErrorKind::Record, reason))
    }

    fn from_json(mut value: Value) -> Result<Self, String> {
        let grouping_rules = match value["schema"].as_u64() {
            Some(LEGACY_SCHEMA) => None,
            Some(SCHEMA) => Some(
                value["grouping_rules"]
                    .as_u64()
                    .filter(|rules| *rules != 0)
                    .ok_or("schema 2 record has no valid grouping_rules")?,
            ),
            _ => return Err(format!("record schema is not {LEGACY_SCHEMA} or {SCHEMA}")),
        };
        let take_text =
            |value: &mut Value, key: &str, kind: &str| match value.get_mut(key).map(Value::take) {
                Some(Value::String(text)) => Ok(text),
                _ => Err(format!("{kind} has no {key}")),
            };
        let number = |v: &Value, key: &str| {
            v[key]
                .as_u64()
                .ok_or_else(|| format!("record has no {key}"))
        };
        let Some(Value::Array(groups)) = value.get_mut("groups").map(Value::take) else {
            return Err("record has no groups".to_owned());
        };
        let groups = groups
            .into_iter()
            .map(|mut g| {
                Ok(Group {
                    key: take_text(&mut g, "key", "group")?,
                    crate_name: take_text(&mut g, "crate", "group")?,
                    copies: number(&g, "copies")?,
                    bytes: number(&g, "bytes")?,
                })
            })
            .collect::<Result<Vec<_>, String>>()?;
        let mut keys = std::collections::HashSet::with_capacity(groups.len());
        for group in &groups {
            if !keys.insert(group.key.as_str()) {
                return Err(format!("duplicate group key {:?}", group.key));
            }
        }
        let (text_bytes, counted_bytes) = (
            number(&value, "text_bytes")?,
            number(&value, "counted_bytes")?,
        );
        if counted_bytes > text_bytes {
            return Err(format!(
                "record counts {counted_bytes} bytes in a {text_bytes} byte text section"
            ));
        }
        let grouped = groups
            .iter()
            .try_fold(0u64, |sum, group| sum.checked_add(group.bytes))
            .ok_or("record group sizes overflow")?;
        if grouped != counted_bytes {
            return Err(format!(
                "record groups add up to {grouped} bytes, not the counted {counted_bytes}"
            ));
        }
        Ok(Self {
            conditions: Conditions {
                name: take_text(&mut value, "name", "record")?,
                triple: take_text(&mut value, "triple", "record")?,
                rustc: take_text(&mut value, "rustc", "record")?,
                build_conditions: take_text(&mut value, "build_conditions", "record")?,
            },
            commit: take_text(&mut value, "head", "record")?,
            grouping_rules,
            analysis: Analysis {
                section: take_text(&mut value, "section", "record")?,
                size_source: None,
                text_bytes,
                file_bytes: number(&value, "file_bytes")?,
                counted_bytes,
                groups,
            },
        })
    }
}

/// A directory of records, one JSON file per executable, conditions and
/// commit. The caller chooses the directory; nothing is read from the
/// environment.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Cache {
    dir: PathBuf,
}

/// What [`Cache::load`] found.
#[derive(Debug)]
#[non_exhaustive]
pub enum Lookup {
    Found(Record),
    /// No record of the commit under the same conditions.
    Missing,
    /// A record exists at `path` but cannot be used (broken file, other
    /// schema).
    #[non_exhaustive]
    Unreadable {
        path: PathBuf,
        error: Error,
    },
}

impl Cache {
    #[must_use]
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Self { dir: dir.into() }
    }

    /// Returns the legacy layout. Use the path returned by [`Cache::store`]
    /// for new records. In the legacy layout,
    /// `<dir>/<triple>/<rustc>/<build key>/<name>/<commit>.json`, each part
    /// with every character other than ASCII letters, digits, `.`, `-` and
    /// `_` written as `_`. Empty, `.` and `..` components become `_`.
    #[must_use]
    pub fn path(&self, conditions: &Conditions, commit: &str) -> PathBuf {
        self.dir
            .join(component(&conditions.triple))
            .join(component(&conditions.rustc))
            .join(conditions.build_key())
            .join(component(&conditions.name))
            .join(format!("{}.json", component(commit)))
    }

    /// Writes the record atomically and returns its current storage path.
    ///
    /// # Errors
    /// Returns an error when the record cannot be written.
    pub fn store(&self, record: &Record) -> Result<PathBuf, Error> {
        self.store_json(record, &record.to_json_string())
    }

    /// Saves the record to the cache and to an explicit path, serializing once.
    /// Both writes are attempted independently.
    pub fn store_with_copy(
        &self,
        record: &Record,
        path: &Path,
    ) -> (Result<PathBuf, Error>, Result<(), Error>) {
        let text = record.to_json_string();
        (self.store_json(record, &text), write_atomic(path, &text))
    }

    fn store_json(&self, record: &Record, text: &str) -> Result<PathBuf, Error> {
        let path = self.record_path(&record.conditions, &record.commit, record.grouping_rules);
        write_atomic(&path, text)?;
        Ok(path)
    }

    /// Reads the record of `commit` under `conditions`, preferring the current
    /// grouping rules and falling back to an unversioned or legacy record.
    #[must_use]
    pub fn load(&self, conditions: &Conditions, commit: &str) -> Lookup {
        for grouping_rules in [Some(GROUPING_RULES), None] {
            let path = self.record_path(conditions, commit, grouping_rules);
            match load_at(path, conditions, commit, grouping_rules) {
                Lookup::Missing => {}
                found => return found,
            }
        }

        // Avoid trying an overlong legacy path for identities which schema 1
        // could not have stored even on file systems with extended paths.
        let path = self.path(conditions, commit);
        if path
            .strip_prefix(&self.dir)
            .is_ok_and(|suffix| suffix.iter().any(|part| part.len() > 255))
        {
            return Lookup::Missing;
        }
        load_at(path, conditions, commit, None)
    }

    fn record_path(
        &self,
        conditions: &Conditions,
        commit: &str,
        grouping_rules: Option<u64>,
    ) -> PathBuf {
        let mut hash = fnv1a(FNV_OFFSET_BASIS, &grouping_rules.unwrap_or(0).to_le_bytes());
        for field in [
            conditions.name.as_str(),
            conditions.triple.as_str(),
            conditions.rustc.as_str(),
            conditions.build_conditions.as_str(),
            commit,
        ] {
            hash = fnv1a(hash, &(field.len() as u64).to_le_bytes());
            hash = fnv1a(hash, field.as_bytes());
        }
        let name: String = conditions
            .name
            .bytes()
            .take(16)
            .map(|byte| {
                if byte.is_ascii_alphanumeric() {
                    char::from(byte.to_ascii_lowercase())
                } else {
                    '-'
                }
            })
            .collect();
        self.dir
            .join("@records-v2")
            .join(format!("{name}-{hash:016x}.json"))
    }
}

fn load_at(
    path: PathBuf,
    conditions: &Conditions,
    commit: &str,
    grouping_rules: Option<u64>,
) -> Lookup {
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Lookup::Missing,
        Err(error) => {
            return Lookup::Unreadable {
                error: Error::io("read", &path, error),
                path,
            };
        }
    };
    match Record::from_json_str(&text) {
        Ok(record)
            if &record.conditions == conditions
                && record.commit == commit
                && record.grouping_rules == grouping_rules =>
        {
            Lookup::Found(record)
        }
        Ok(_) => Lookup::Missing,
        Err(error) => Lookup::Unreadable {
            error: error.with_path(&path),
            path,
        },
    }
}

/// Writes `text` to `path` through a file next to it and a rename, so a
/// reader never sees half a record.
///
/// # Errors
/// Returns an I/O error when the directory or file cannot be written.
fn write_atomic(path: &Path, text: &str) -> Result<(), Error> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| Error::io("create", parent, e))?;
    }
    // Each writer has its own partial file, so two runs recording the same
    // commit at once (two worktrees, say) do not truncate each other.
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let (partial, mut file) = create_partial(path, &NEXT)?;
    let written = file.write_all(text.as_bytes());
    drop(file);
    let result = written
        .map_err(|e| Error::io("write", &partial, e))
        .and_then(|()| std::fs::rename(&partial, path).map_err(|e| Error::io("write", path, e)));
    if result.is_err() {
        let _ = std::fs::remove_file(&partial);
    }
    result
}

fn create_partial(
    path: &Path,
    next: &std::sync::atomic::AtomicU64,
) -> Result<(PathBuf, std::fs::File), Error> {
    loop {
        let sequence = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let partial =
            path.with_extension(format!("json.{}.{sequence}.partial", std::process::id()));
        match std::fs::File::create_new(&partial) {
            Ok(file) => return Ok((partial, file)),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(Error::io("create", &partial, error)),
        }
    }
}

const FNV_OFFSET_BASIS: u64 = 0xcbf2_9ce4_8422_2325;
const FNV_PRIME: u64 = 0x0100_0000_01b3;

/// FNV-1a is used to locate a candidate. The record still has to match the
/// complete requested identity.
fn fnv1a(mut hash: u64, bytes: &[u8]) -> u64 {
    for &byte in bytes {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(FNV_PRIME);
    }
    hash
}

fn build_key(conditions: &str) -> String {
    format!("{:016x}", fnv1a(FNV_OFFSET_BASIS, conditions.as_bytes()))
}

fn component(text: &str) -> String {
    if matches!(text, "" | "." | "..") {
        return "_".to_owned();
    }
    text.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_') {
                c
            } else {
                '_'
            }
        })
        .collect()
}

#[cfg(test)]
mod tests;
