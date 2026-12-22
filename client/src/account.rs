//! A saved login: a small JSON file for `--account`.
//!
//! No message here repeats anything from the file, because it could be the
//! password. For the same reason the account has no `Debug`, and the JSON
//! library's own messages, which quote values, are not shown.

use std::path::Path;

use serde_json::{Map, Value};

pub struct SavedAccount {
    pub user: String,
    pub password: String,
    /// Enters the world with this character at once.
    pub character: Option<String>,
}

const KEYS: [&str; 3] = ["user", "password", "character"];

impl SavedAccount {
    /// The error is for the player.
    pub fn load(path: &Path) -> Result<Self, String> {
        std::fs::read_to_string(path)
            .map_err(|error| error.to_string())
            .and_then(|text| Self::parse(&text))
            .map_err(|why| format!("Cannot use the account file {}: {why}", path.display()))
    }

    fn parse(text: &str) -> Result<Self, String> {
        // Some Windows editors put a mark in front of the text.
        let text = text.trim_start_matches('\u{feff}');
        let value: Value = serde_json::from_str(text).map_err(|error| {
            format!(
                "it is not valid JSON (line {}, column {}).",
                error.line(),
                error.column()
            )
        })?;
        let Value::Object(fields) = value else {
            return Err("it must be a JSON object: { \"user\": ... }.".into());
        };
        if fields.keys().any(|key| !KEYS.contains(&key.as_str())) {
            return Err(
                "it has an unknown key. Only \"user\", \"password\" and \"character\" are known."
                    .into(),
            );
        }
        let required = |key| word(&fields, key)?.ok_or(format!("\"{key}\" is missing."));
        Ok(Self {
            user: required("user")?,
            password: required("password")?,
            character: word(&fields, "character")?,
        })
    }
}

fn word(fields: &Map<String, Value>, key: &str) -> Result<Option<String>, String> {
    match fields.get(key) {
        None => Ok(None),
        Some(Value::String(text)) if text.is_empty() => Err(format!("\"{key}\" is empty.")),
        Some(Value::String(text)) => Ok(Some(text.clone())),
        Some(_) => Err(format!("\"{key}\" must be a text in quotes.")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn error(text: &str) -> String {
        match SavedAccount::parse(text) {
            Ok(_) => panic!("accepted: {text}"),
            Err(error) => error,
        }
    }

    #[test]
    fn a_character_may_be_left_out() {
        let account =
            SavedAccount::parse("\u{feff}{\"user\": \"Ann\", \"password\": \" p#\\\"=1 \"}")
                .ok()
                .unwrap();
        assert_eq!(account.user, "Ann");
        assert_eq!(account.password, " p#\"=1 ");
        assert_eq!(account.character, None);
        let text = r#"{"user": "Ann", "password": "x", "character": "Mira"}"#;
        let account = SavedAccount::parse(text).ok().unwrap();
        assert_eq!(account.character.as_deref(), Some("Mira"));
    }

    #[test]
    fn the_example_works() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../accounts/example.json");
        assert!(SavedAccount::load(&path).is_ok());
    }

    #[test]
    fn mistakes_are_explained_without_the_password() {
        for (text, expected) in [
            ("", "not valid JSON"),
            ("{\"user\": \"Ann\",\n \"password\": hunter2}", "line 2"),
            (r#"{"user": "Ann", "password": "hunter2"} x"#, "not valid"),
            (r#"["Ann", "hunter2"]"#, "JSON object"),
            (r#""hunter2""#, "JSON object"),
            (r#"{"user": "Ann", "hunter2": "password"}"#, "unknown key"),
            (r#"{"password": "hunter2"}"#, "\"user\" is missing"),
            (r#"{"user": "Ann"}"#, "\"password\" is missing"),
            (
                r#"{"user": "", "password": "hunter2"}"#,
                "\"user\" is empty",
            ),
            (
                r#"{"user": "Ann", "password": 4711}"#,
                "\"password\" must be",
            ),
            (
                r#"{"user": "Ann", "password": "hunter2", "character": null}"#,
                "\"character\" must be",
            ),
        ] {
            let error = error(text);
            assert!(error.contains(expected), "{text}: {error}");
            assert!(!error.contains("hunter2") && !error.contains("4711"));
        }
    }

    #[test]
    fn a_missing_file_is_named() {
        let error = SavedAccount::load(Path::new("no/such.json")).err().unwrap();
        assert!(error.contains("such.json"), "{error}");
    }
}
