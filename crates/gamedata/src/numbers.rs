//! From the text keys of the data files to ids. Files are read as plain
//! tables; every key in them that refers to something is replaced by the id
//! here, once, and only then the tables become data holders.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use ids::Id;
use serde::de::DeserializeOwned;
use toml::{Table, Value};

use crate::DataError;

/// A data file, as it is taken apart.
pub(crate) struct File {
    path: PathBuf,
    /// For messages: "monsters.toml".
    pub name: String,
    rest: Table,
}

/// One `[[...]]` of a file.
pub(crate) struct Entry {
    /// For messages: "monsters.toml, monster wolf".
    pub name: String,
    pub table: Table,
}

impl File {
    pub fn read(path: &Path) -> Result<Self, DataError> {
        let text = std::fs::read_to_string(path).map_err(|source| DataError::Io {
            path: path.to_owned(),
            source,
        })?;
        let rest = toml::from_str(&text).map_err(|source| DataError::Parse {
            path: path.to_owned(),
            source: Box::new(source),
        })?;
        let name = path.file_name().unwrap_or_default();
        Ok(Self {
            path: path.to_owned(),
            name: name.to_string_lossy().into_owned(),
            rest,
        })
    }

    /// Takes a value of its own out of the file. None if it is not there.
    pub fn take<T: DeserializeOwned>(&mut self, field: &str) -> Result<Option<T>, DataError> {
        let value = self.rest.remove(field).map(Value::try_into).transpose();
        value.map_err(|source| self.wrong(source))
    }

    /// Takes all `[[kind]]` out of the file.
    pub fn entries(&mut self, kind: &str) -> Result<Vec<Entry>, DataError> {
        let tables: Vec<Table> = self.take(kind)?.unwrap_or_default();
        let entries = tables.into_iter().enumerate().map(|(i, table)| {
            let name = match table.get("key") {
                Some(Value::String(key)) => format!("{}, {kind} {key}", self.name),
                _ => format!("{}, {kind} number {}", self.name, i + 1),
            };
            Entry { name, table }
        });
        Ok(entries.collect())
    }

    /// The whole file, or what is left of it, as one entry.
    pub fn into_entry(self) -> Entry {
        Entry {
            name: self.name,
            table: self.rest,
        }
    }

    /// Refuses what nobody has taken: it is misspelled.
    pub fn finish(self) -> Result<(), DataError> {
        match self.rest.keys().next() {
            None => Ok(()),
            Some(field) => Err(DataError::Invalid(format!(
                "{}: unknown field `{field}`",
                self.name
            ))),
        }
    }

    fn wrong(&self, source: toml::de::Error) -> DataError {
        DataError::Parse {
            path: self.path.clone(),
            source: Box::new(source),
        }
    }
}

impl Entry {
    pub fn error(&self, what: impl std::fmt::Display) -> DataError {
        DataError::Invalid(format!("{}: {what}", self.name))
    }

    /// Copies of all `[[kind]]` within this entry, to be checked. What is no
    /// list of tables is refused when the holder is made.
    pub fn entries(&self, kind: &str) -> Vec<Entry> {
        let list = self.table.get(kind).and_then(Value::as_array);
        let tables = list.into_iter().flatten().filter_map(Value::as_table);
        let entries = tables.enumerate().map(|(i, table)| {
            let name = match table.get("key") {
                Some(Value::String(key)) => format!("{}, {kind} {key}", self.name),
                _ => format!("{}, {kind} number {}", self.name, i + 1),
            };
            let table = table.clone();
            Entry { name, table }
        });
        entries.collect()
    }

    /// Replaces the keys at `path`, which goes through tables and lists alike,
    /// for example `["loot", "item"]`. What is not there needs no id.
    pub fn resolve<I: Id>(&mut self, path: &[&str], ids: &Numbers<I>) -> Result<(), DataError> {
        self.replace(path, &|key| Ok(i64::from(ids.id_of(key)?.number()).into()))
    }

    pub fn replace(
        &mut self,
        path: &[&str],
        id_of: &dyn Fn(&str) -> Result<Value, String>,
    ) -> Result<(), DataError> {
        let Some((field, rest)) = path.split_first() else {
            return Ok(());
        };
        let replaced = match self.table.get_mut(*field) {
            Some(value) => replace(value, rest, id_of),
            None => Ok(()),
        };
        replaced.map_err(|e| self.error(format!("{}: {e}", path.join("."))))
    }

    pub fn into_holder<T: DeserializeOwned>(self) -> Result<T, DataError> {
        let holder = Value::Table(self.table).try_into();
        holder.map_err(|e| DataError::Invalid(format!("{}: {e}", self.name)))
    }
}

fn replace(
    value: &mut Value,
    path: &[&str],
    id_of: &dyn Fn(&str) -> Result<Value, String>,
) -> Result<(), String> {
    match (value, path) {
        (Value::Array(list), _) => list.iter_mut().try_for_each(|v| replace(v, path, id_of)),
        (Value::Table(table), [field, rest @ ..]) => match table.get_mut(*field) {
            Some(value) => replace(value, rest, id_of),
            None => Ok(()),
        },
        (value, []) => {
            let Value::String(key) = &*value else {
                return Err(format!("{value} is not a key"));
            };
            *value = id_of(key)?;
            Ok(())
        }
        (value, _) => Err(format!("{value} is not a table")),
    }
}

/// The ids and keys of one kind, from all files that have such things.
pub(crate) struct Numbers<I> {
    /// Ids of deleted things.
    retired: HashSet<I>,
    ids: HashMap<String, I>,
    /// Which entry has an id.
    users: HashMap<I, String>,
}

impl<I: Id> Numbers<I> {
    pub fn new() -> Self {
        Self {
            retired: HashSet::new(),
            ids: HashMap::new(),
            users: HashMap::new(),
        }
    }

    /// Takes a list of retired ids out of a file. All have to be known before
    /// the first [`Numbers::add`].
    pub fn retire(&mut self, file: &mut File, field: &str) -> Result<(), DataError> {
        for number in file.take::<Vec<i64>>(field)?.unwrap_or_default() {
            let id = I::from_number(number)
                .map_err(|e| DataError::Invalid(format!("{}: {field}: {e}", file.name)))?;
            self.retired.insert(id);
        }
        Ok(())
    }

    /// Checks the `id` and the `key` of an entry and remembers them.
    pub fn add(&mut self, entry: &Entry) -> Result<(), DataError> {
        let kind = I::KIND;
        let id = match entry.table.get("id") {
            None => return Err(entry.error("has no id")),
            Some(Value::Integer(number)) => I::from_number(*number).map_err(|e| entry.error(e))?,
            Some(other) => return Err(entry.error(format!("the id {other} is not a number"))),
        };
        let Some(Value::String(key)) = entry.table.get("key") else {
            return Err(entry.error("has no key"));
        };
        let allowed = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_';
        if key.is_empty() || !key.chars().all(allowed) {
            return Err(entry.error(format!(
                "{kind} key {key:?} must be lowercase letters, digits or _"
            )));
        }
        if self.retired.contains(&id) {
            return Err(entry.error(format!(
                "id {id} was that of a deleted {kind} and cannot be used again"
            )));
        }
        if let Some(other) = self.users.insert(id, entry.name.clone()) {
            return Err(entry.error(format!("duplicate {kind} id {id}, also of {other}")));
        }
        if self.ids.insert(key.clone(), id).is_some() {
            return Err(entry.error(format!("duplicate {kind} key {key:?}")));
        }
        Ok(())
    }

    pub fn id_of(&self, key: &str) -> Result<I, String> {
        let id = self.ids.get(key).copied();
        id.ok_or_else(|| format!("there is no {} {key:?}", I::KIND))
    }
}
