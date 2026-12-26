//! Handles: what several users share of one file, counted.

use std::cell::{OnceCell, RefCell};
use std::collections::HashMap;
use std::rc::{Rc, Weak};

use super::files::Reader;

/// Something that was made of a file and is shared by everybody who asks for
/// the same path. Cloning is cheap. With the last handle it is dropped, and
/// the next one who asks loads it again.
pub struct Handle<T>(Rc<Slot<T>>);

struct Slot<T> {
    path: String,
    /// Empty until it is loaded.
    value: OnceCell<T>,
    /// Keeps the file in use.
    _reader: Reader,
}

impl<T> Clone for Handle<T> {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}

impl<T> Handle<T> {
    /// `None` while it is not loaded yet. Today everything is loaded before
    /// its handle is given out; whoever draws with a handle should still leave
    /// out what is not there, so that loading can move to another thread.
    pub fn get(&self) -> Option<&T> {
        self.0.value.get()
    }

    /// Below `assets`. For loading a file again that has changed, which
    /// nothing does yet.
    #[allow(dead_code)]
    pub fn path(&self) -> &str {
        &self.0.path
    }

    /// How many handles there are of it.
    #[cfg(test)]
    pub fn users(&self) -> usize {
        Rc::strong_count(&self.0)
    }
}

/// The things of one kind that are in use, by their paths.
pub struct Shelf<T> {
    known: RefCell<HashMap<String, Weak<Slot<T>>>>,
}

impl<T> Default for Shelf<T> {
    fn default() -> Self {
        Self {
            known: RefCell::default(),
        }
    }
}

impl<T> Shelf<T> {
    /// The handle of a path. `load` is only called if nobody has one.
    pub fn get<E>(
        &self,
        path: &str,
        reader: Reader,
        load: impl FnOnce(&Reader) -> Result<T, E>,
    ) -> Result<Handle<T>, E> {
        let known = self.known.borrow().get(path).and_then(Weak::upgrade);
        if let Some(slot) = known {
            return Ok(Handle(slot));
        }
        let value = OnceCell::from(load(&reader)?);
        let slot = Rc::new(Slot {
            path: path.to_owned(),
            value,
            _reader: reader,
        });
        let mut known = self.known.borrow_mut();
        // What was dropped leaves its entry behind.
        known.retain(|_, slot| slot.strong_count() > 0);
        known.insert(path.to_owned(), Rc::downgrade(&slot));
        Ok(Handle(slot))
    }

    /// The paths that are in use, with the number of their handles.
    pub fn in_use(&self) -> Vec<(String, usize)> {
        let known = self.known.borrow();
        let alive = known.iter().filter(|(_, slot)| slot.strong_count() > 0);
        let mut all: Vec<_> = alive
            .map(|(path, slot)| (path.clone(), slot.strong_count()))
            .collect();
        all.sort();
        all
    }
}

#[cfg(test)]
mod tests {
    use super::super::files::Files;
    use super::*;
    use crate::game::testing;

    #[test]
    fn a_thing_is_loaded_once_shared_and_dropped_with_its_last_user() {
        let files = Files::new(testing::assets());
        let shelf = Shelf::<u32>::default();
        let loads = std::cell::Cell::new(0);
        let ask = |path: &str| {
            shelf.get(path, Reader::new(&files), |reader| {
                loads.set(loads.get() + 1);
                reader.bytes(path).map(|bytes| bytes.len() as u32)
            })
        };
        let barrel = ask("models/barrel.glb").unwrap();
        let again = ask("models/barrel.glb").unwrap();
        assert_eq!(loads.get(), 1);
        assert_eq!(barrel.get(), again.get());
        assert!(barrel.get().is_some_and(|bytes| *bytes > 0));
        assert_eq!((barrel.path(), barrel.users()), ("models/barrel.glb", 2));
        assert_eq!(shelf.in_use(), [("models/barrel.glb".to_owned(), 2)]);
        assert_eq!(files.in_use(), [("models/barrel.glb".to_owned(), 1)]);

        drop(barrel);
        assert_eq!(shelf.in_use(), [("models/barrel.glb".to_owned(), 1)]);
        drop(again);
        assert!(shelf.in_use().is_empty() && files.in_use().is_empty());
        // Nobody has it any more: it is read again.
        let _barrel = ask("models/barrel.glb").unwrap();
        assert_eq!(loads.get(), 2);
    }

    #[test]
    fn what_cannot_be_loaded_is_not_kept() {
        let files = Files::new(testing::assets());
        let shelf = Shelf::<u32>::default();
        let missing = shelf.get("models/nothing.glb", Reader::new(&files), |reader| {
            reader.bytes("models/nothing.glb").map(|_| 0)
        });
        assert!(missing.is_err());
        assert!(shelf.in_use().is_empty() && files.in_use().is_empty());
    }
}
