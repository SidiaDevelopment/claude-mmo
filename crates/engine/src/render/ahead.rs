//! Parts of the renderer that are only made when something first needs them, which takes a
//! tenth of a second for some. Whoever knows that they will be needed can have them made on
//! a thread before; see `Context::make_ahead`.

use std::thread::JoinHandle;

/// Something that a thread may be making already.
pub(super) struct Ahead<T>(Option<JoinHandle<T>>);

impl<T> Default for Ahead<T> {
    fn default() -> Self {
        Self(None)
    }
}

impl<T: Send + 'static> Ahead<T> {
    pub fn begin(&mut self, make: impl FnOnce() -> T + Send + 'static) {
        if self.0.is_none() {
            self.0 = Some(std::thread::spawn(make));
        }
    }

    /// What the thread has made, or else what `make` does. Waits for the thread.
    pub fn take_or(&mut self, make: impl FnOnce() -> T) -> T {
        let made = self.0.take().and_then(|thread| thread.join().ok());
        made.unwrap_or_else(make)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_is_made_once_and_also_if_the_thread_fails() {
        let mut ahead = Ahead::default();
        ahead.begin(|| 1);
        ahead.begin(|| 2);
        assert_eq!(ahead.take_or(|| 3), 1);
        assert_eq!(ahead.take_or(|| 3), 3);
        ahead.begin(|| panic!("on purpose, in a test"));
        assert_eq!(ahead.take_or(|| 4), 4);
    }
}
