//! How map files are written: JSON with one entry per line, always the same for the
//! same map, so that a change of one thing is a change of one line.

use std::io::{self, Write};

use serde::de::DeserializeOwned;
use serde::Serialize;
use serde_json::ser::{Formatter, Serializer};
use serde_json::{Map, Value};

/// One line of JSON with a space after each comma, colon and brace, and numbers with
/// the fewest digits that read back equal.
#[derive(Default)]
struct OneLine {
    /// Whether the innermost object has nothing in it yet.
    empty: bool,
}

/// 5 instead of 5.0, and 0 instead of -0.
fn number(writer: &mut (impl Write + ?Sized), value: impl std::fmt::Display) -> io::Result<()> {
    let text = value.to_string();
    writer.write_all(if text == "-0" { "0" } else { &text }.as_bytes())
}

impl Formatter for OneLine {
    fn write_f32<W: ?Sized + Write>(&mut self, writer: &mut W, value: f32) -> io::Result<()> {
        number(writer, value)
    }

    fn write_f64<W: ?Sized + Write>(&mut self, writer: &mut W, value: f64) -> io::Result<()> {
        number(writer, value)
    }

    fn begin_array_value<W: ?Sized + Write>(
        &mut self,
        writer: &mut W,
        first: bool,
    ) -> io::Result<()> {
        writer.write_all(if first { b"" } else { b", " })
    }

    fn begin_object<W: ?Sized + Write>(&mut self, writer: &mut W) -> io::Result<()> {
        self.empty = true;
        writer.write_all(b"{")
    }

    fn begin_object_key<W: ?Sized + Write>(
        &mut self,
        writer: &mut W,
        first: bool,
    ) -> io::Result<()> {
        self.empty = false;
        writer.write_all(if first { b" " } else { b", " })
    }

    fn begin_object_value<W: ?Sized + Write>(&mut self, writer: &mut W) -> io::Result<()> {
        writer.write_all(b": ")
    }

    fn end_object<W: ?Sized + Write>(&mut self, writer: &mut W) -> io::Result<()> {
        let end: &[u8] = if self.empty { b"}" } else { b" }" };
        self.empty = false;
        writer.write_all(end)
    }
}

/// A value on one line.
pub fn line(value: &impl Serialize) -> String {
    let mut out = Vec::new();
    let mut serializer = Serializer::with_formatter(&mut out, OneLine::default());
    // Fails only for maps whose keys are no text; no file of ours has such.
    value
        .serialize(&mut serializer)
        .expect("a map can always be written");
    String::from_utf8(out).expect("JSON is text")
}

/// A file as it is put together: one field per line, and one entry per line in lists.
pub struct Page(String);

impl Page {
    pub fn new() -> Self {
        Self("{".into())
    }

    fn name(&mut self, name: &str) {
        let end = if self.0.len() == 1 { "" } else { "," };
        self.0 += &format!("{end}\n  \"{name}\": ");
    }

    pub fn field(&mut self, name: &str, value: &impl Serialize) {
        self.name(name);
        self.0 += &line(value);
    }

    pub fn list<T: Serialize>(&mut self, name: &str, entries: &[T]) {
        self.name(name);
        if entries.is_empty() {
            self.0 += "[]";
            return;
        }
        let lines: Vec<String> = entries.iter().map(|e| format!("    {}", line(e))).collect();
        self.0 += &format!("[\n{}\n  ]", lines.join(",\n"));
    }

    pub fn finish(self) -> String {
        self.0 + "\n}\n"
    }
}

/// The top level of a file, whose fields are taken out one by one.
pub struct Fields {
    /// For messages: "town.map".
    file: String,
    fields: Map<String, Value>,
}

impl Fields {
    /// `format`: the field with the number of the version.
    pub fn read(file: &str, text: &str, format: &str, version: u64) -> Result<Self, String> {
        let value: Value = serde_json::from_str(text).map_err(|e| format!("{file}: {e}"))?;
        let Value::Object(fields) = value else {
            return Err(format!("{file}: it must be one object in braces"));
        };
        let mut fields = Self {
            file: file.into(),
            fields,
        };
        let found: u64 = fields.required(format)?;
        if found != version {
            return Err(format!(
                "{file}: it has version {found} of the format instead of {version}"
            ));
        }
        Ok(fields)
    }

    pub fn error(&self, what: impl std::fmt::Display) -> String {
        format!("{}: {what}", self.file)
    }

    pub fn required<T: DeserializeOwned>(&mut self, name: &str) -> Result<T, String> {
        let value = self.optional(name)?;
        value.ok_or_else(|| self.error(format!("has no `{name}`")))
    }

    pub fn optional<T: DeserializeOwned>(&mut self, name: &str) -> Result<Option<T>, String> {
        let Some(value) = self.fields.remove(name) else {
            return Ok(None);
        };
        let value = serde_json::from_value(value);
        value
            .map(Some)
            .map_err(|e| self.error(format!("{name}: {e}")))
    }

    /// The entries of a list; an error names the one that is wrong. A list that is not
    /// there is empty.
    pub fn list<T: DeserializeOwned>(&mut self, name: &str, kind: &str) -> Result<Vec<T>, String> {
        let entries: Vec<Value> = self.optional(name)?.unwrap_or_default();
        let entries = entries.into_iter().enumerate().map(|(i, entry)| {
            let which = ["key", "n", "id"].iter().find_map(|f| match entry.get(f) {
                Some(Value::String(key)) => Some(key.clone()),
                Some(Value::Number(number)) => Some(number.to_string()),
                _ => None,
            });
            let which = which.unwrap_or_else(|| format!("number {}", i + 1));
            serde_json::from_value(entry).map_err(|e| self.error(format!("{kind} {which}: {e}")))
        });
        entries.collect()
    }

    /// Refuses what nobody has taken: it is misspelled.
    pub fn finish(self) -> Result<(), String> {
        match self.fields.keys().next() {
            None => Ok(()),
            Some(field) => Err(self.error(format!("unknown field `{field}`"))),
        }
    }
}

/// For `skip_serializing_if`.
pub fn is_zero(value: &f32) -> bool {
    *value == 0.0
}

pub fn is_one(value: &f32) -> bool {
    *value == 1.0
}

pub fn one() -> f32 {
    1.0
}

pub fn is_false(value: &bool) -> bool {
    !value
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Serialize)]
    struct Sample {
        a: f32,
        b: Vec<f32>,
        c: std::collections::BTreeMap<String, f64>,
    }

    #[test]
    fn numbers_are_as_short_as_they_can_be() {
        let mut sample = Sample {
            a: -0.0,
            b: vec![1.0, 0.1, -17.353, 1e-7],
            c: Default::default(),
        };
        assert_eq!(
            line(&sample),
            r#"{ "a": 0, "b": [1, 0.1, -17.353, 0.0000001], "c": {} }"#
        );
        sample.c.insert("x".into(), 6.5);
        assert!(line(&sample).ends_with(r#""c": { "x": 6.5 } }"#));
    }
}
