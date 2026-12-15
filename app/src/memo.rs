//! A picture that depends on a constant is built once and shared, not rebuilt with every scene.

use std::cell::RefCell;
use std::collections::HashMap;
use std::hash::Hash;
use std::rc::Rc;

/// Values built on first use per key and handed out as shared handles.
pub struct Memo<K, V> {
    made: RefCell<HashMap<K, Rc<V>>>,
}

impl<K: Eq + Hash, V> Memo<K, V> {
    pub fn new() -> Self {
        Self {
            made: RefCell::new(HashMap::new()),
        }
    }

    /// The value for `key`: `build` runs only when there is none yet.
    pub fn get(&self, key: K, build: impl FnOnce() -> V) -> Rc<V> {
        if let Some(value) = self.made.borrow().get(&key) {
            return Rc::clone(value);
        }
        // Not under the borrow: a build may itself ask the memo for another key.
        let value = Rc::new(build());
        self.made.borrow_mut().entry(key).or_insert(value).clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    #[test]
    fn the_second_get_of_a_key_does_not_build_again() {
        let memo = Memo::new();
        let builds = Cell::new(0);
        let make = || {
            builds.set(builds.get() + 1);
            7
        };
        let first = memo.get(600, make);
        let second = memo.get(600, make);
        assert_eq!(builds.get(), 1);
        assert!(Rc::ptr_eq(&first, &second));
    }

    #[test]
    fn another_key_builds_its_own() {
        let memo = Memo::new();
        let builds = Cell::new(0);
        let make = || {
            builds.set(builds.get() + 1);
            builds.get()
        };
        assert_eq!(*memo.get(1, make), 1);
        assert_eq!(*memo.get(2, make), 2);
        assert_eq!(*memo.get(1, make), 1);
    }
}
