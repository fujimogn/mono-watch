//! The recorded result of one executable, its cache path and its report.

use std::io::Write as _;
use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use crate::read::{Analysis, Group};

const SCHEMA: u64 = 1;

/// One analysis with the conditions it was built under.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Record {
    pub name: String,
    pub triple: String,
    pub rustc: String,
    /// Free text that names everything that changes code generation
    /// (profile, features, rustflags, target CPU). Its hash is part of the
    /// cache path, so records built differently are never compared.
    pub build_conditions: String,
    pub head: String,
    pub analysis: Analysis,
}

impl Record {
    #[must_use]
    pub fn to_json(&self) -> Value {
        let a = &self.analysis;
        json!({
            "schema": SCHEMA,
            "name": self.name,
            "triple": self.triple,
            "rustc": self.rustc,
            "build_conditions": self.build_conditions,
            "build_key": build_key(&self.build_conditions),
            "head": self.head,
            "section": a.section,
            "text_bytes": a.text_bytes,
            "file_bytes": a.file_bytes,
            "counted_bytes": a.counted_bytes,
            "groups": a.groups.iter().map(|g| json!({
                "key": g.key, "crate": g.krate, "copies": g.copies, "bytes": g.bytes,
            })).collect::<Vec<_>>(),
        })
    }

    /// The record as JSON text, the same bytes as `to_json` serialized by
    /// `serde_json` with its `preserve_order` feature off (the default),
    /// which writes the keys of a map sorted.
    ///
    /// Written directly, without building a `Value` per group. The keys are
    /// in the order `serde_json` writes a map (sorted), and strings go
    /// through `serde_json`'s own escaping.
    #[must_use]
    pub fn to_json_string(&self) -> String {
        let a = &self.analysis;
        let mut out: Vec<u8> = Vec::with_capacity(256 + 96 * a.groups.len());
        let text = |out: &mut Vec<u8>, key: &str, value: &str| {
            let _ = write!(out, "\"{key}\":");
            serde_json::to_writer(&mut *out, value).expect("a string always serializes");
        };
        out.push(b'{');
        text(&mut out, "build_conditions", &self.build_conditions);
        out.push(b',');
        text(&mut out, "build_key", &build_key(&self.build_conditions));
        let _ = write!(
            out,
            ",\"counted_bytes\":{},\"file_bytes\":{},\"groups\":[",
            a.counted_bytes, a.file_bytes
        );
        for (i, group) in a.groups.iter().enumerate() {
            if i > 0 {
                out.push(b',');
            }
            let _ = write!(
                out,
                "{{\"bytes\":{},\"copies\":{},",
                group.bytes, group.copies
            );
            text(&mut out, "crate", &group.krate);
            out.push(b',');
            text(&mut out, "key", &group.key);
            out.push(b'}');
        }
        out.extend_from_slice(b"],");
        text(&mut out, "head", &self.head);
        out.push(b',');
        text(&mut out, "name", &self.name);
        out.push(b',');
        text(&mut out, "rustc", &self.rustc);
        let _ = write!(out, ",\"schema\":{SCHEMA},");
        text(&mut out, "section", &a.section);
        let _ = write!(out, ",\"text_bytes\":{},", a.text_bytes);
        text(&mut out, "triple", &self.triple);
        out.push(b'}');
        String::from_utf8(out).expect("JSON written from strings is UTF-8")
    }

    /// # Errors
    /// Returns a reason when the value is not a schema 1 record.
    pub fn from_json(value: &Value) -> Result<Self, String> {
        if value["schema"].as_u64() != Some(SCHEMA) {
            return Err("record schema is not 1".to_owned());
        }
        let text = |key: &str| {
            value[key]
                .as_str()
                .map(str::to_owned)
                .ok_or_else(|| format!("record has no {key}"))
        };
        let number = |v: &Value, key: &str| {
            v[key]
                .as_u64()
                .ok_or_else(|| format!("record has no {key}"))
        };
        let groups = value["groups"]
            .as_array()
            .ok_or("record has no groups")?
            .iter()
            .map(|g| {
                Ok(Group {
                    key: g["key"].as_str().ok_or("group has no key")?.to_owned(),
                    krate: g["crate"].as_str().ok_or("group has no crate")?.to_owned(),
                    copies: number(g, "copies")?,
                    bytes: number(g, "bytes")?,
                })
            })
            .collect::<Result<Vec<_>, String>>()?;
        let (text_bytes, counted_bytes) = (
            number(value, "text_bytes")?,
            number(value, "counted_bytes")?,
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
            name: text("name")?,
            triple: text("triple")?,
            rustc: text("rustc")?,
            build_conditions: text("build_conditions")?,
            head: text("head")?,
            analysis: Analysis {
                section: text("section")?,
                text_bytes,
                file_bytes: number(value, "file_bytes")?,
                counted_bytes,
                groups,
            },
        })
    }

    #[must_use]
    pub fn cache_path(&self, cache_dir: &Path) -> PathBuf {
        cache_path(
            cache_dir,
            &self.name,
            &self.triple,
            &self.rustc,
            &self.build_conditions,
            &self.head,
        )
    }
}

/// Writes `text` to `path` through a file next to it and a rename, so a
/// reader never sees half a record.
///
/// # Errors
/// Returns a one-line reason when the directory or file cannot be written.
pub fn write_atomic(path: &Path, text: &str) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("cannot create {}: {e}", parent.display()))?;
    }
    // Each writer has its own partial file, so two runs recording the same
    // commit at once (two worktrees, say) do not truncate each other.
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let unique = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let partial = path.with_extension(format!("json.{}.{unique}.partial", std::process::id()));
    let result = std::fs::write(&partial, text)
        .map_err(|e| format!("cannot write {}: {e}", partial.display()))
        .and_then(|()| {
            std::fs::rename(&partial, path)
                .map_err(|e| format!("cannot write {}: {e}", path.display()))
        });
    if result.is_err() {
        let _ = std::fs::remove_file(&partial);
    }
    result
}

/// FNV-1a 64 of the build conditions as 16 hex digits. Stable across Rust
/// versions, unlike `DefaultHasher`.
#[must_use]
pub fn build_key(conditions: &str) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in conditions.bytes() {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    format!("{hash:016x}")
}

/// `<dir>/<triple>/<rustc>/<build key>/<name>/<commit>.json`.
#[must_use]
pub fn cache_path(
    cache_dir: &Path,
    name: &str,
    triple: &str,
    rustc: &str,
    build_conditions: &str,
    commit: &str,
) -> PathBuf {
    cache_dir
        .join(component(triple))
        .join(component(rustc))
        .join(build_key(build_conditions))
        .join(component(name))
        .join(format!("{}.json", component(commit)))
}

fn component(text: &str) -> String {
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
