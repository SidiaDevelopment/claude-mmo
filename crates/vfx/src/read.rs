//! Reading the fields of one JSON object, so that every mistake is said in
//! plain words with the place and the field, and no field is left unread
//! without a word.

use serde_json::{Map, Value};

use crate::curve::{describe, number, read_curve, Curve, Piece};

/// What is wrong with a file (it is not used) and what was put right (it is).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Problems {
    pub errors: Vec<String>,
    pub warnings: Vec<String>,
}

/// What to do with a number outside its range.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Limit {
    /// The file is refused.
    Error(f32, f32),
    /// The nearest allowed number is used, with a warning.
    Clamp(f32, f32),
}

impl Limit {
    fn range(self) -> (f32, f32) {
        match self {
            Limit::Error(low, high) | Limit::Clamp(low, high) => (low, high),
        }
    }

    fn words(self) -> String {
        let (low, high) = self.range();
        if high == f32::MAX {
            format!("at least {low}")
        } else if low == f32::MIN {
            format!("at most {high}")
        } else {
            format!("from {low} to {high}")
        }
    }
}

/// Any number.
pub(crate) const ANY: Limit = Limit::Error(f32::MIN, f32::MAX);

/// The fields of one object. Every field that is asked for counts as known;
/// [`finish`](Self::finish) reports the others.
pub(crate) struct Fields<'a> {
    map: &'a Map<String, Value>,
    /// Where this is, for messages: `layer "ring 1"`.
    place: String,
    known: Vec<&'static str>,
    pub problems: Problems,
}

impl<'a> Fields<'a> {
    pub fn new(map: &'a Map<String, Value>, place: impl Into<String>) -> Self {
        Self {
            map,
            place: place.into(),
            known: Vec::new(),
            problems: Problems::default(),
        }
    }

    pub fn place(&self) -> &str {
        &self.place
    }

    pub fn rename(&mut self, place: String) {
        self.place = place;
    }

    pub fn error(&mut self, field: &str, message: impl AsRef<str>) {
        let message = format!("{}: \"{field}\": {}", self.place, message.as_ref());
        self.problems.errors.push(message);
    }

    pub fn warn(&mut self, field: &str, message: impl AsRef<str>) {
        let message = format!("{}: \"{field}\": {}", self.place, message.as_ref());
        self.problems.warnings.push(message);
    }

    /// The field as it is in the file, if it is there.
    pub fn raw(&mut self, field: &'static str) -> Option<&'a Value> {
        if !self.known.contains(&field) {
            self.known.push(field);
        }
        self.map.get(field)
    }

    pub fn has(&mut self, field: &'static str) -> bool {
        self.raw(field).is_some()
    }

    fn expected(&mut self, field: &str, what: &str, found: &Value) {
        self.error(field, format!("expected {what}, found {}", describe(found)));
    }

    /// Reports a field that must be there.
    pub fn missing(&mut self, field: &str, what: &str) {
        self.error(field, format!("is missing; expected {what}"));
    }

    fn limited(&mut self, field: &str, value: f32, limit: Limit) -> Option<f32> {
        let (low, high) = limit.range();
        if (low..=high).contains(&value) {
            return Some(value);
        }
        match limit {
            Limit::Error(..) => {
                self.error(field, format!("must be {}, found {value}", limit.words()));
                None
            }
            Limit::Clamp(..) => {
                let used = value.clamp(low, high);
                self.warn(
                    field,
                    format!("{value} is not {}; {used} is used", limit.words()),
                );
                Some(used)
            }
        }
    }

    /// A number, if the field is there and sound.
    pub fn number(&mut self, field: &'static str, limit: Limit) -> Option<f32> {
        let value = self.raw(field)?;
        match number(value) {
            Some(n) => self.limited(field, n, limit),
            None => {
                self.expected(field, "a number", value);
                None
            }
        }
    }

    /// A time in seconds, as exactly as the file has it.
    pub fn seconds(&mut self, field: &'static str, limit: Limit) -> Option<f64> {
        let value = self.raw(field)?;
        let exact = value.as_f64().filter(|n| n.is_finite());
        let Some(exact) = exact else {
            self.expected(field, "a number", value);
            return None;
        };
        let used = self.limited(field, exact as f32, limit)?;
        // Only what was out of range is not what the file has.
        Some(if used == exact as f32 {
            exact
        } else {
            f64::from(used)
        })
    }

    pub fn number_or(&mut self, field: &'static str, default: f32, limit: Limit) -> f32 {
        self.number(field, limit).unwrap_or(default)
    }

    pub fn text(&mut self, field: &'static str) -> Option<&'a str> {
        let value = self.raw(field)?;
        let text = value.as_str();
        if text.is_none() {
            self.expected(field, "a text in quotes", value);
        }
        text
    }

    pub fn flag(&mut self, field: &'static str, default: bool) -> bool {
        match self.raw(field) {
            None => default,
            Some(Value::Bool(flag)) => *flag,
            Some(other) => {
                self.expected(field, "true or false", other);
                default
            }
        }
    }

    /// One of some names.
    pub fn choice<T: Copy>(&mut self, field: &'static str, options: &[(&str, T)]) -> Option<T> {
        let value = self.raw(field)?;
        let names: Vec<&str> = options.iter().map(|(name, _)| *name).collect();
        let Some(text) = value.as_str() else {
            let what = format!("one of: {}", names.join(", "));
            self.expected(field, &what, value);
            return None;
        };
        let found = options.iter().find(|(name, _)| *name == text);
        if found.is_none() {
            self.error(field, unknown("value", text, &names));
        }
        found.map(|(_, choice)| *choice)
    }

    /// A fixed list of numbers, each within the limit.
    pub fn list<const N: usize>(&mut self, field: &'static str, limit: Limit) -> Option<[f32; N]>
    where
        [f32; N]: Piece,
    {
        let value = self.raw(field)?;
        let Some(list) = <[f32; N]>::read(value) else {
            self.expected(field, <[f32; N]>::EXPECTED, value);
            return None;
        };
        let mut out = list;
        for n in &mut out {
            *n = self.limited(field, *n, limit)?;
        }
        Some(out)
    }

    /// A constant or key frames; without the field the default. A range of a
    /// number given as two (`[0.5, 1.5]`) is not one of these.
    pub fn curve<T: Piece>(&mut self, field: &'static str, default: T, limit: Limit) -> Curve<T> {
        let Some(value) = self.raw(field) else {
            return Curve::constant(default);
        };
        let mut curve = match read_curve::<T>(value) {
            Ok(curve) => curve,
            Err(message) => {
                self.error(field, message);
                return Curve::constant(default);
            }
        };
        let (low, high) = limit.range();
        let (least, most) = curve.extent();
        if least < low || most > high {
            let outside = if least < low { least } else { most };
            match limit {
                Limit::Error(..) => {
                    self.error(field, format!("must be {}, found {outside}", limit.words()));
                }
                Limit::Clamp(..) => {
                    let used = outside.clamp(low, high);
                    self.warn(
                        field,
                        format!("{outside} is not {}; {used} is used", limit.words()),
                    );
                    curve.change(|value| value.each(|n| n.clamp(low, high)));
                }
            }
        }
        curve
    }

    /// The problems so far, without a word about fields that nothing asked
    /// for: for an object that could not be made sense of as a whole.
    pub fn give_up(self) -> Problems {
        self.problems
    }

    /// Reports every field that nothing asked for, and gives up the problems.
    pub fn finish(mut self) -> Problems {
        for field in self.map.keys() {
            if !self.known.contains(&field.as_str()) {
                let message = unknown("field", field, &self.known);
                self.problems
                    .errors
                    .push(format!("{}: {message}", self.place));
            }
        }
        self.problems
    }
}

/// "unknown field "colour"; did you mean "color"? There are: ...".
pub(crate) fn unknown(what: &str, name: &str, known: &[&str]) -> String {
    let close = known
        .iter()
        .map(|candidate| (distance(name, candidate), *candidate))
        .filter(|(far, candidate)| *far <= (candidate.len() / 3).max(1))
        .min_by_key(|(far, _)| *far);
    let meant = match close {
        Some((_, candidate)) => format!(" did you mean \"{candidate}\"?"),
        None => String::new(),
    };
    let list = if known.is_empty() {
        "none".to_owned()
    } else {
        known.join(", ")
    };
    format!("unknown {what} \"{name}\";{meant} there are: {list}")
}

/// Letters to change to make one word of the other.
fn distance(a: &str, b: &str) -> usize {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, from) in a.iter().enumerate() {
        let mut corner = row[0];
        row[0] = i + 1;
        for (j, to) in b.iter().enumerate() {
            let change = corner + usize::from(from != to);
            corner = row[j + 1];
            row[j + 1] = change.min(corner + 1).min(row[j] + 1);
        }
    }
    row[b.len()]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_typo_is_met_with_the_word_that_was_meant() {
        let known = ["color", "alpha", "size"];
        let message = unknown("field", "colour", &known);
        assert_eq!(
            message,
            "unknown field \"colour\"; did you mean \"color\"? there are: color, alpha, size"
        );
        assert!(!unknown("field", "zzzzzz", &known).contains("did you mean"));
        assert_eq!(distance("kitten", "sitting"), 3);
    }
}
