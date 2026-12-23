//! Numbers, sizes and colours that change over the life of a layer: either one
//! value, or key frames with an easing for each step between two of them.

use std::fmt::Debug;

use serde_json::Value;

/// How a value moves from one key frame to the next. The name stands at the key
/// that is moved **to**.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Ease {
    /// Evenly.
    #[default]
    Linear,
    /// Slowly at both ends.
    Smooth,
    /// Slowly at first, then faster.
    In,
    /// Fast at first, then slower.
    Out,
    /// As `In`, more so.
    InStrong,
    /// As `Out`, more so.
    OutStrong,
    /// Past the value and back to it.
    Overshoot,
    /// Stays at the previous value and jumps at the key.
    Step,
}

impl Ease {
    /// The names in a file.
    pub const NAMES: [(&'static str, Ease); 8] = [
        ("linear", Ease::Linear),
        ("smooth", Ease::Smooth),
        ("in", Ease::In),
        ("out", Ease::Out),
        ("in_strong", Ease::InStrong),
        ("out_strong", Ease::OutStrong),
        ("overshoot", Ease::Overshoot),
        ("step", Ease::Step),
    ];

    /// The part of the way that is gone at this part of the time, both from 0
    /// to 1 (`Overshoot` goes above 1 on the way).
    pub fn apply(self, part: f32) -> f32 {
        let x = part.clamp(0.0, 1.0);
        match self {
            Ease::Linear => x,
            Ease::Smooth => x * x * (3.0 - 2.0 * x),
            Ease::In => x * x,
            Ease::Out => 1.0 - (1.0 - x) * (1.0 - x),
            Ease::InStrong => x * x * x * x,
            Ease::OutStrong => 1.0 - (1.0 - x).powi(4),
            Ease::Overshoot => {
                let (back, y) = (1.70158, x - 1.0);
                1.0 + (back + 1.0) * y * y * y + back * y * y
            }
            Ease::Step => {
                if x >= 1.0 {
                    1.0
                } else {
                    0.0
                }
            }
        }
    }
}

/// What a [`Curve`] can be of: a number, two or three numbers, or a colour.
pub trait Piece: Copy + PartialEq + Debug {
    /// How the file says one value, in words.
    const EXPECTED: &'static str;
    /// Key frames of it, as an example for a message.
    const EXAMPLE: &'static str;
    /// `None` if the JSON is not one value of this kind.
    fn read(value: &Value) -> Option<Self>;
    fn mix(self, to: Self, part: f32) -> Self;
    fn each(self, change: impl Fn(f32) -> f32) -> Self;
    fn numbers(&self) -> &[f32];
}

pub(crate) fn number(value: &Value) -> Option<f32> {
    let n = value.as_f64()? as f32;
    n.is_finite().then_some(n)
}

fn numbers<const N: usize>(value: &Value) -> Option<[f32; N]> {
    let list = value.as_array()?;
    if list.len() != N {
        return None;
    }
    let mut out = [0.0; N];
    for (to, from) in out.iter_mut().zip(list) {
        *to = number(from)?;
    }
    Some(out)
}

impl Piece for f32 {
    const EXPECTED: &'static str = "a number";
    const EXAMPLE: &'static str = "[[0, 0.0], [0.2, 1.0, \"out\"], [1, 0.0]]";
    fn read(value: &Value) -> Option<Self> {
        number(value)
    }
    fn mix(self, to: Self, part: f32) -> Self {
        self + (to - self) * part
    }
    fn each(self, change: impl Fn(f32) -> f32) -> Self {
        change(self)
    }
    fn numbers(&self) -> &[f32] {
        std::slice::from_ref(self)
    }
}

impl Piece for [f32; 2] {
    const EXPECTED: &'static str = "two numbers like [1, 0.5]";
    const EXAMPLE: &'static str = "[[0, [0, 0]], [1, [1, 0.5], \"out\"]]";
    fn read(value: &Value) -> Option<Self> {
        numbers(value)
    }
    fn mix(self, to: Self, part: f32) -> Self {
        [self[0].mix(to[0], part), self[1].mix(to[1], part)]
    }
    fn each(self, change: impl Fn(f32) -> f32) -> Self {
        self.map(change)
    }
    fn numbers(&self) -> &[f32] {
        self
    }
}

impl Piece for [f32; 3] {
    const EXPECTED: &'static str = "three numbers like [0, 1.5, 0]";
    const EXAMPLE: &'static str = "[[0, [0, 0, 0]], [1, [0, 2, 0], \"out\"]]";
    fn read(value: &Value) -> Option<Self> {
        numbers(value)
    }
    fn mix(self, to: Self, part: f32) -> Self {
        [
            self[0].mix(to[0], part),
            self[1].mix(to[1], part),
            self[2].mix(to[2], part),
        ]
    }
    fn each(self, change: impl Fn(f32) -> f32) -> Self {
        self.map(change)
    }
    fn numbers(&self) -> &[f32] {
        self
    }
}

/// A colour: red, green, blue and how much is seen. Without the fourth number
/// in the file that is 1.
impl Piece for [f32; 4] {
    const EXPECTED: &'static str = "a colour like [4, 2, 0.5] or [4, 2, 0.5, 0.8]";
    const EXAMPLE: &'static str = "[[0, [4, 2, 0.5]], [1, [1, 0.2, 0], \"in\"]]";
    fn read(value: &Value) -> Option<Self> {
        numbers(value).or_else(|| numbers::<3>(value).map(|[r, g, b]| [r, g, b, 1.0]))
    }
    fn mix(self, to: Self, part: f32) -> Self {
        [
            self[0].mix(to[0], part),
            self[1].mix(to[1], part),
            self[2].mix(to[2], part),
            self[3].mix(to[3], part),
        ]
    }
    fn each(self, change: impl Fn(f32) -> f32) -> Self {
        self.map(change)
    }
    fn numbers(&self) -> &[f32] {
        self
    }
}

/// One key frame.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Key<T> {
    /// The part of the layer's life, 0 to 1.
    pub at: f32,
    pub value: T,
    /// How the value gets here from the key before.
    pub ease: Ease,
}

/// A value over the life of a layer. Before the first key it is the first
/// value, after the last key the last.
#[derive(Debug, Clone, PartialEq)]
pub struct Curve<T> {
    first: Key<T>,
    /// The keys after the first; their times rise.
    rest: Vec<Key<T>>,
}

impl<T: Piece> Curve<T> {
    /// The same value all the time.
    pub fn constant(value: T) -> Self {
        Self {
            first: Key {
                at: 0.0,
                value,
                ease: Ease::Linear,
            },
            rest: Vec::new(),
        }
    }

    /// `None` without keys or if their times do not rise.
    pub fn from_keys(keys: Vec<Key<T>>) -> Option<Self> {
        let rising = keys.windows(2).all(|pair| pair[0].at < pair[1].at);
        let mut keys = keys.into_iter();
        let first = keys.next()?;
        rising.then(|| Self {
            first,
            rest: keys.collect(),
        })
    }

    pub fn is_constant(&self) -> bool {
        self.rest.is_empty()
    }

    pub fn keys(&self) -> impl Iterator<Item = &Key<T>> {
        std::iter::once(&self.first).chain(&self.rest)
    }

    /// The value at this part of the layer's life.
    pub fn at(&self, part: f32) -> T {
        let mut from = &self.first;
        // Also for a time that is not a number.
        if part.partial_cmp(&from.at) != Some(std::cmp::Ordering::Greater) {
            return from.value;
        }
        for to in &self.rest {
            if part < to.at {
                let gone = (part - from.at) / (to.at - from.at).max(f32::MIN_POSITIVE);
                return match to.ease {
                    Ease::Step => from.value,
                    ease => from.value.mix(to.value, ease.apply(gone)),
                };
            }
            from = to;
        }
        from.value
    }

    /// Changes the value of every key.
    pub(crate) fn change(&mut self, change: impl Fn(T) -> T) {
        self.first.value = change(self.first.value);
        for key in &mut self.rest {
            key.value = change(key.value);
        }
    }

    /// The smallest and the largest number in any key.
    pub(crate) fn extent(&self) -> (f32, f32) {
        let all = self.keys().flat_map(|key| key.value.numbers().to_vec());
        all.fold((f32::MAX, f32::MIN), |(low, high), n| {
            (low.min(n), high.max(n))
        })
    }
}

/// Reads a constant or key frames. The error says what was expected.
pub(crate) fn read_curve<T: Piece>(value: &Value) -> Result<Curve<T>, String> {
    if let Some(constant) = T::read(value) {
        return Ok(Curve::constant(constant));
    }
    let expected = || {
        format!(
            "expected {} or key frames like {}, found {}",
            T::EXPECTED,
            T::EXAMPLE,
            describe(value)
        )
    };
    let list = value.as_array().ok_or_else(expected)?;
    if list.is_empty() || !list.iter().all(Value::is_array) {
        return Err(expected());
    }
    let mut keys: Vec<Key<T>> = Vec::with_capacity(list.len());
    for (index, entry) in list.iter().enumerate() {
        let wrong = |what: String| format!("key frame {}: {what}", index + 1);
        let parts = entry.as_array().map(Vec::as_slice).unwrap_or(&[]);
        let (at, value, ease) = match parts {
            [at, value] => (at, value, None),
            [at, value, ease] => (at, value, Some(ease)),
            _ => {
                return Err(wrong(format!(
                    "expected [time, value] or [time, value, \"easing\"], found {}",
                    describe(entry)
                )))
            }
        };
        let at = number(at)
            .filter(|at| (0.0..=1.0).contains(at))
            .ok_or_else(|| {
                wrong(format!(
                    "the time must be a number from 0 (the layer begins) to 1 (it ends), found {}",
                    describe(at)
                ))
            })?;
        let value = T::read(value).ok_or_else(|| {
            wrong(format!(
                "expected {} as the value, found {}",
                T::EXPECTED,
                describe(value)
            ))
        })?;
        let ease = match ease {
            None => Ease::Linear,
            Some(name) => {
                let found = Ease::NAMES.iter().find(|(known, _)| name == known);
                found.map(|(_, ease)| *ease).ok_or_else(|| {
                    let names: Vec<&str> = Ease::NAMES.iter().map(|(name, _)| *name).collect();
                    wrong(format!(
                        "unknown easing {}; there are: {}",
                        describe(name),
                        names.join(", ")
                    ))
                })?
            }
        };
        if let Some(before) = keys.last() {
            if at <= before.at {
                return Err(wrong(format!(
                    "its time {at} does not come after {} of the key frame before; times must rise",
                    before.at
                )));
            }
        }
        keys.push(Key { at, value, ease });
    }
    Curve::from_keys(keys).ok_or_else(expected)
}

/// What a piece of JSON is, for a message.
pub(crate) fn describe(value: &Value) -> String {
    match value {
        Value::Null => "null".to_owned(),
        Value::Bool(flag) => format!("{flag}"),
        Value::Number(n) => format!("the number {n}"),
        Value::String(text) => format!("the text \"{text}\""),
        Value::Array(list) if list.len() <= 4 && !list.iter().any(Value::is_object) => {
            format!("the list {value}")
        }
        Value::Array(list) => format!("a list of {}", list.len()),
        Value::Object(_) => "an object {...}".to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn curve<T: Piece>(value: Value) -> Curve<T> {
        read_curve(&value).unwrap()
    }

    #[test]
    fn a_constant_is_the_same_at_every_time() {
        let c: Curve<f32> = curve(json!(2.5));
        assert!(c.is_constant());
        assert_eq!([c.at(-1.0), c.at(0.0), c.at(0.7), c.at(9.0)], [2.5; 4]);
        let c: Curve<[f32; 3]> = curve(json!([1, 2, 3]));
        assert_eq!(c.at(0.3), [1.0, 2.0, 3.0]);
        let c: Curve<[f32; 4]> = curve(json!([1, 2, 3]));
        assert_eq!(c.at(0.3), [1.0, 2.0, 3.0, 1.0]);
    }

    #[test]
    fn keys_hold_before_the_first_and_after_the_last() {
        let c: Curve<f32> = curve(json!([[0.2, 1.0], [0.6, 3.0], [0.8, 0.0]]));
        assert_eq!(c.at(0.0), 1.0);
        assert_eq!(c.at(0.2), 1.0);
        assert!((c.at(0.4) - 2.0).abs() < 1e-6);
        assert_eq!(c.at(0.6), 3.0);
        assert!((c.at(0.7) - 1.5).abs() < 1e-6);
        assert_eq!(c.at(0.8), 0.0);
        assert_eq!(c.at(1.0), 0.0);
        assert_eq!(c.at(f32::NAN), 1.0);
    }

    #[test]
    fn every_easing_begins_at_0_and_ends_at_1() {
        for (name, ease) in Ease::NAMES {
            assert_eq!(ease.apply(0.0), 0.0, "{name}");
            assert!((ease.apply(1.0) - 1.0).abs() < 1e-6, "{name}");
        }
        assert_eq!(Ease::Linear.apply(0.25), 0.25);
        assert_eq!(Ease::Smooth.apply(0.5), 0.5);
        assert!(Ease::In.apply(0.5) < 0.5 && Ease::InStrong.apply(0.5) < Ease::In.apply(0.5));
        assert!(Ease::Out.apply(0.5) > 0.5 && Ease::OutStrong.apply(0.5) > Ease::Out.apply(0.5));
        assert!(Ease::Overshoot.apply(0.7) > 1.0);
        assert_eq!(Ease::Step.apply(0.99), 0.0);
    }

    #[test]
    fn the_easing_of_a_key_is_for_the_way_to_it() {
        let c: Curve<f32> = curve(json!([[0, 0.0], [0.5, 1.0, "out"], [1, 0.0, "step"]]));
        assert!(c.at(0.25) > 0.7);
        // A step stays until its key.
        assert_eq!(c.at(0.75), 1.0);
        assert_eq!(c.at(0.999), 1.0);
        assert_eq!(c.at(1.0), 0.0);
    }

    #[test]
    fn colours_are_mixed_part_by_part() {
        let c: Curve<[f32; 4]> = curve(json!([[0, [8, 4, 0]], [1, [0, 0, 2, 0]]]));
        assert_eq!(c.at(0.5), [4.0, 2.0, 1.0, 0.5]);
    }

    #[test]
    fn mistakes_in_keys_are_named() {
        let wrong = |value: Value| read_curve::<f32>(&value).unwrap_err();
        assert!(wrong(json!("high")).contains("expected a number or key frames like"));
        assert!(wrong(json!("high")).contains("found the text \"high\""));
        assert!(wrong(json!([0, 1])).contains("expected a number or key frames"));
        assert!(wrong(json!([[0, 1], [0.5]])).contains("key frame 2: expected [time, value]"));
        assert!(wrong(json!([[0, 1], [1.5, 2]])).contains("key frame 2: the time must be"));
        assert!(wrong(json!([[0.5, 1], [0.5, 2]])).contains("times must rise"));
        assert!(wrong(json!([[0, 1], [1, 2, "bouncy"]])).contains("unknown easing"));
        assert!(wrong(json!([[0, 1], [1, 2, "bouncy"]])).contains("overshoot"));
        assert!(wrong(json!([[0, [1, 2]]])).contains("expected a number as the value"));
        let wrong = read_curve::<[f32; 3]>(&json!([1, 2])).unwrap_err();
        assert!(wrong.contains("expected three numbers"), "{wrong}");
    }
}
