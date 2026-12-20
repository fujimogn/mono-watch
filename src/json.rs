//! Writes the report and record schemas with fixed field order.

use std::io::Write as _;

/// Writes JSON values into one buffer, with `serde_json`'s escaping for
/// strings, in a fixed key order.
pub(crate) struct Out(Vec<u8>);

impl Out {
    pub(crate) fn with_capacity(capacity: usize) -> Self {
        Self(Vec::with_capacity(capacity))
    }

    pub(crate) fn finish(self) -> String {
        String::from_utf8(self.0).expect("JSON written from strings is UTF-8")
    }

    pub(crate) fn raw(&mut self, text: &str) {
        self.0.extend_from_slice(text.as_bytes());
    }

    fn key(&mut self, key: &'static str) {
        if !matches!(self.0.last(), Some(b'{' | b'[')) {
            self.0.push(b',');
        }
        // Field names are fixed ASCII identifiers in the two schemas.
        debug_assert!(
            key.bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
        );
        self.0.push(b'"');
        self.0.extend_from_slice(key.as_bytes());
        self.0.extend_from_slice(b"\":");
    }

    fn string(&mut self, value: &str) {
        serde_json::to_writer(&mut self.0, value).expect("a string always serializes");
    }

    pub(crate) fn text(&mut self, key: &'static str, value: &str) {
        self.key(key);
        self.string(value);
    }

    pub(crate) fn nonempty_text(&mut self, key: &'static str, value: &str) {
        self.optional_text(key, (!value.is_empty()).then_some(value));
    }

    pub(crate) fn optional_text(&mut self, key: &'static str, value: Option<&str>) {
        match value {
            Some(value) => self.text(key, value),
            None => self.null(key),
        }
    }

    pub(crate) fn strings<'a>(
        &mut self,
        key: &'static str,
        values: impl IntoIterator<Item = &'a str>,
    ) {
        self.open(key, "[");
        for (index, value) in values.into_iter().enumerate() {
            if index > 0 {
                self.raw(",");
            }
            self.string(value);
        }
        self.raw("]");
    }

    pub(crate) fn number(&mut self, key: &'static str, value: impl std::fmt::Display) {
        self.key(key);
        let _ = write!(self.0, "{value}");
    }

    pub(crate) fn null(&mut self, key: &'static str) {
        self.key(key);
        self.raw("null");
    }

    pub(crate) fn boolean(&mut self, key: &'static str, value: bool) {
        self.key(key);
        self.raw(if value { "true" } else { "false" });
    }

    pub(crate) fn open(&mut self, key: &'static str, bracket: &str) {
        self.key(key);
        self.raw(bracket);
    }

    pub(crate) fn element(&mut self) {
        if !matches!(self.0.last(), Some(b'[')) {
            self.0.push(b',');
        }
        self.0.push(b'{');
    }
}
