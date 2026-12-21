//! Regular expressions that are only in memory while they are in use.
//!
//! The patterns that read file names and titles run in bursts (a scan, a matching pass) with hours
//! between them. Compiled, with their match buffers, they take about 0.7 MB; compiling them all
//! takes less than a millisecond. So each thread compiles a pattern when it first needs it and
//! [`release`] drops them all after the burst.

use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use regex_lite::{Captures, Match, Regex, Replacer};

/// A pattern to keep in a `static`.
pub(crate) struct Pattern(&'static str);

thread_local! {
    /// The patterns this thread has compiled, by the address and length of their text.
    static COMPILED: RefCell<HashMap<(*const u8, usize), Rc<Regex>>> = RefCell::default();
}

/// Drops the patterns this thread has compiled; they are compiled again when needed.
pub(crate) fn release() {
    COMPILED.with(|c| *c.borrow_mut() = HashMap::new());
}

impl Pattern {
    pub const fn new(text: &'static str) -> Pattern {
        Pattern(text)
    }

    /// The compiled pattern, for iterating over matches (the iterators borrow it).
    pub fn get(&self) -> Rc<Regex> {
        COMPILED.with(|c| c.borrow_mut().entry((self.0.as_ptr(), self.0.len())).or_insert_with(|| Rc::new(Regex::new(self.0).unwrap())).clone())
    }

    pub fn is_match(&self, s: &str) -> bool {
        self.get().is_match(s)
    }

    pub fn find<'h>(&self, s: &'h str) -> Option<Match<'h>> {
        self.get().find(s)
    }

    pub fn captures<'h>(&self, s: &'h str) -> Option<Captures<'h>> {
        self.get().captures(s)
    }

    pub fn replace<'h>(&self, s: &'h str, with: impl Replacer) -> Cow<'h, str> {
        self.get().replace(s, with)
    }

    pub fn replace_all<'h>(&self, s: &'h str, with: impl Replacer) -> Cow<'h, str> {
        self.get().replace_all(s, with)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    static WORD: Pattern = Pattern::new(r"[a-z]+");
    static NUMBER: Pattern = Pattern::new(r"\d+");

    #[test]
    fn a_released_pattern_works_again() {
        assert_eq!(WORD.find("12 ab").unwrap().as_str(), "ab");
        release();
        COMPILED.with(|c| assert!(c.borrow().is_empty()));
        // A replacement may use another pattern, or even release them all.
        let out = WORD.replace_all("ab 1 cd", |caps: &Captures| {
            release();
            NUMBER.replace(&format!("{}1", &caps[0]), "x").into_owned()
        });
        assert_eq!(out, "abx 1 cdx");
    }
}
