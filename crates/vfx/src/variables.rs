//! Numbers and colours of an effect that have a name, so that they can be
//! set from outside: by a variant, by the editor. A layer names one with
//! `"$name"` where a number or a colour would stand.

use std::collections::{BTreeMap, BTreeSet};

use ids::AssetId;
use serde_json::{json, Map, Value};

use crate::curve::describe;
use crate::read::{unknown, Fields, Problems};

/// What a variable is set to.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Setting {
    Number(f32),
    /// Red, green and blue; more than 1 glows.
    Color([f32; 3]),
}

impl Setting {
    fn of(value: &Value) -> Option<Self> {
        if let Some(number) = value.as_f64() {
            return Some(Self::Number(number as f32));
        }
        let list = value.as_array().filter(|list| list.len() == 3)?;
        let mut color = [0.0; 3];
        for (to, from) in color.iter_mut().zip(list) {
            *to = from.as_f64()? as f32;
        }
        Some(Self::Color(color))
    }

    fn json(self, times: f32) -> Value {
        match self {
            Self::Number(number) => json!(number * times),
            Self::Color(color) => json!(color.map(|part| part * times)),
        }
    }

    fn kind(self) -> &'static str {
        match self {
            Self::Number(_) => "a number",
            Self::Color(_) => "a colour",
        }
    }
}

/// One variable as its effect declares it.
#[derive(Debug, Clone, PartialEq)]
pub struct Variable {
    pub name: String,
    /// What it is for.
    pub note: String,
    /// What it is without anybody setting it.
    pub default: Setting,
    /// A number stays between these. For a colour: of each part.
    pub least: f32,
    pub most: f32,
}

/// What some variables are set to, by their names.
pub type Settings = BTreeMap<String, Setting>;

/// Sets of settings with a name each: the same effect in blue, larger, weaker.
/// They are in a `.variants` file, which the editor writes and which names the effect by
/// its id, and are played as `NAME:VARIANT`.
pub type Variants = BTreeMap<String, Settings>;

/// The version of the format of a `.variants` file.
const VERSION: u64 = 1;

/// A `.variants` file.
#[derive(Debug, Clone, PartialEq)]
pub struct VariantsFile {
    /// Whose variants they are.
    pub effect: AssetId,
    /// What it is called, for whoever reads the file. Nothing goes by it.
    pub name: String,
    pub variants: Variants,
}

fn plain(name: &str) -> bool {
    let fits = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_';
    !name.is_empty() && name.chars().all(fits)
}

/// The variables that the effect declares in `"variables"`.
pub(crate) fn declared(f: &mut Fields) -> Vec<Variable> {
    let mut variables = Vec::new();
    let Some(value) = f.raw("variables") else {
        return variables;
    };
    let Some(map) = value.as_object() else {
        let found = describe(value);
        f.error(
            "variables",
            format!("expected an object of variables by their names, found {found}"),
        );
        return variables;
    };
    for (name, value) in map {
        let mut wrong = |message: String| f.error("variables", format!("\"{name}\": {message}"));
        if !plain(name) {
            wrong("a name is made of small letters, digits and _".to_owned());
            continue;
        }
        let Some(fields) = value.as_object() else {
            wrong(format!(
                "expected an object like {{\"value\": 1, \"least\": 0, \"most\": 2}}, found {}",
                describe(value)
            ));
            continue;
        };
        let known = ["value", "least", "most", "note"];
        if let Some(other) = fields.keys().find(|key| !known.contains(&key.as_str())) {
            wrong(unknown("field", other, &known));
            continue;
        }
        let Some(default) = fields.get("value").and_then(Setting::of) else {
            wrong("\"value\" must be a number or a colour [r, g, b]".to_owned());
            continue;
        };
        let bound = |field: &str| fields.get(field).and_then(Value::as_f64).map(|n| n as f32);
        let (least, most) = match (default, bound("least"), bound("most")) {
            (_, Some(least), Some(most)) if least < most => (least, most),
            (_, Some(_), Some(_)) => {
                wrong("\"least\" must be less than \"most\"".to_owned());
                continue;
            }
            (Setting::Color(_), None, None) => (0.0, 1.0),
            _ => {
                wrong("needs \"least\" and \"most\", the numbers it may be set between".to_owned());
                continue;
            }
        };
        let parts = match default {
            Setting::Number(number) => vec![number],
            Setting::Color(color) => color.to_vec(),
        };
        if parts.iter().any(|part| *part < least || *part > most) {
            wrong(format!("\"value\" is not between {least} and {most}"));
            continue;
        }
        let note = fields.get("note").and_then(Value::as_str).unwrap_or("");
        variables.push(Variable {
            name: name.clone(),
            note: note.to_owned(),
            default,
            least,
            most,
        });
    }
    variables
}

/// What each variable is: its default, or what `settings` say, kept within
/// its bounds. What does not fit is said.
pub(crate) fn settled(
    variables: &[Variable],
    settings: &Settings,
    problems: &mut Problems,
) -> Settings {
    let mut all = Settings::new();
    for variable in variables {
        let mut now = variable.default;
        match (settings.get(&variable.name), variable.default) {
            (None, _) => {}
            (Some(Setting::Number(n)), Setting::Number(_)) => {
                now = Setting::Number(n.clamp(variable.least, variable.most));
            }
            (Some(Setting::Color(c)), Setting::Color(_)) => {
                now = Setting::Color(c.map(|part| part.clamp(variable.least, variable.most)));
            }
            (Some(other), default) => problems.warnings.push(format!(
                "the variable \"{}\" is {}, but was set to {}; it stays as it is",
                variable.name,
                default.kind(),
                other.kind()
            )),
        }
        all.insert(variable.name.clone(), now);
    }
    let names: Vec<&str> = variables.iter().map(|v| v.name.as_str()).collect();
    for name in settings
        .keys()
        .filter(|name| !names.contains(&name.as_str()))
    {
        let message = unknown("variable", name, &names);
        problems
            .warnings
            .push(format!("a setting is left out: {message}"));
    }
    all
}

/// Puts what the variables are in the place of every `"$name"` in the layers.
/// `"$name * 2"` is so many times it, `"$name.r"` one part of a colour.
pub(crate) fn filled(
    layers: &Value,
    variables: &[Variable],
    settings: &Settings,
    problems: &mut Problems,
) -> Value {
    let mut used = BTreeSet::new();
    let mut layers = layers.clone();
    fill(&mut layers, settings, &mut used, problems);
    for variable in variables {
        if !used.contains(&variable.name) {
            problems.warnings.push(format!(
                "the variable \"{0}\" is used nowhere: write \"${0}\" where it belongs",
                variable.name
            ));
        }
    }
    layers
}

fn fill(
    value: &mut Value,
    settings: &Settings,
    used: &mut BTreeSet<String>,
    problems: &mut Problems,
) {
    match value {
        Value::String(text) if text.starts_with('$') => match put(text, settings, used) {
            Ok(now) => *value = now,
            Err(message) => problems.errors.push(format!("\"{text}\": {message}")),
        },
        Value::Array(list) => {
            for entry in list {
                fill(entry, settings, used, problems);
            }
        }
        Value::Object(map) => {
            for (_, entry) in map.iter_mut() {
                fill(entry, settings, used, problems);
            }
        }
        _ => {}
    }
}

fn put(text: &str, settings: &Settings, used: &mut BTreeSet<String>) -> Result<Value, String> {
    let (what, times) = match text[1..].split_once('*') {
        Some((what, times)) => {
            let times: f32 = times
                .trim()
                .parse()
                .map_err(|_| format!("after * a number is expected, found \"{}\"", times.trim()))?;
            (what.trim(), times)
        }
        None => (text[1..].trim(), 1.0),
    };
    let (name, part) = match what.split_once('.') {
        Some((name, part)) => (name, Some(part)),
        None => (what, None),
    };
    let Some(setting) = settings.get(name) else {
        let names: Vec<&str> = settings.keys().map(String::as_str).collect();
        let message = unknown("variable", name, &names);
        return Err(format!(
            "{message} (declare it in \"variables\" of the effect)"
        ));
    };
    used.insert(name.to_owned());
    match (setting, part) {
        (setting, None) => Ok(setting.json(times)),
        (Setting::Color(color), Some(part)) => {
            match ["r", "g", "b"].iter().position(|p| *p == part) {
                Some(index) => Ok(json!(color[index] * times)),
                None => Err(format!("a colour has the parts r, g and b, not \"{part}\"")),
            }
        }
        (Setting::Number(_), Some(_)) => Err(format!("\"{name}\" is a number and has no parts")),
    }
}

/// Reads the text of a `.variants` file.
pub fn read_variants(text: &str) -> Result<VariantsFile, String> {
    let value: Value =
        serde_json::from_str(text).map_err(|error| format!("is not sound JSON: {error}"))?;
    let expected =
        |what: &str, found: &Value| format!("expected {what}, found {}", describe(found));
    let file = value
        .as_object()
        .ok_or_else(|| expected("an object with an effect and its variants", &value))?;
    let known = ["version", "effect", "name", "variants"];
    if let Some(other) = file.keys().find(|key| !known.contains(&key.as_str())) {
        return Err(unknown("field", other, &known));
    }
    if file.get("version").and_then(Value::as_u64) != Some(VERSION) {
        return Err(format!(
            "\"version\": this game reads version {VERSION} only"
        ));
    }
    let effect = file.get("effect").and_then(Value::as_str);
    let effect = effect.ok_or("\"effect\": expected the id of the effect")?;
    let effect = effect.parse().map_err(|e| format!("\"effect\": {e}"))?;
    let name = file.get("name").and_then(Value::as_str).unwrap_or_default();
    let map = file.get("variants").unwrap_or(&Value::Null);
    let map = map
        .as_object()
        .ok_or_else(|| expected("an object of variants in \"variants\"", map))?;
    let mut variants = Variants::new();
    for (name, value) in map {
        let wrong = |message: String| format!("variant \"{name}\": {message}");
        if !plain(name) {
            return Err(wrong(
                "a name is made of small letters, digits and _".into(),
            ));
        }
        let fields = value
            .as_object()
            .ok_or_else(|| wrong(format!("expected an object, found {}", describe(value))))?;
        let mut settings = Settings::new();
        for (variable, value) in fields {
            let setting = Setting::of(value).ok_or_else(|| {
                wrong(format!(
                    "\"{variable}\" must be a number or a colour [r, g, b]"
                ))
            })?;
            settings.insert(variable.clone(), setting);
        }
        variants.insert(name.clone(), settings);
    }
    Ok(VariantsFile {
        effect,
        name: name.to_owned(),
        variants,
    })
}

/// The text of a `.variants` file. `name`: what the effect is called now.
pub fn write_variants(effect: AssetId, name: &str, variants: &Variants) -> String {
    let mut all = Map::new();
    for (name, settings) in variants {
        let settings: Map<String, Value> = settings
            .iter()
            .map(|(variable, setting)| (variable.clone(), setting.json(1.0)))
            .collect();
        all.insert(name.clone(), Value::Object(settings));
    }
    let variants = serde_json::to_string_pretty(&Value::Object(all)).unwrap_or_default();
    let variants = variants.replace('\n', "\n  ");
    let name = Value::from(name);
    format!(
        "{{\n  \"version\": {VERSION},\n  \"effect\": \"{effect}\",\n  \"name\": {name},\n  \
         \"variants\": {variants}\n}}\n"
    )
}

/// Whether this can be the name of a variant.
pub fn variant_name(name: &str) -> bool {
    plain(name)
}
