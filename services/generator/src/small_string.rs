// Copyright 2026 The Quotehuna Authors
// SPDX-License-Identifier: Apache-2.0

use std::borrow::Borrow;
use std::hash::{Hash, Hasher};
use std::{fmt, mem::MaybeUninit, ops::Deref};
use steel::rvals::SteelString;

const INLINE_CAP: usize = 15;

#[derive(Clone)]
pub enum SmallString {
    Inline {
        len: u8,
        data: [MaybeUninit<u8>; INLINE_CAP],
    },
    Heap(Box<String>),
}

impl SmallString {
    pub fn new() -> Self {
        Self::Inline {
            len: 0,
            data: [MaybeUninit::<u8>::uninit(); INLINE_CAP],
        }
    }

    pub fn as_str(&self) -> &str {
        match self {
            Self::Inline { len, data } => unsafe {
                // SAFETY: the first `len` bytes were initialized from valid UTF-8
                // and `len` is never larger than INLINE_CAP.
                let bytes = std::slice::from_raw_parts(data.as_ptr() as *const u8, *len as usize);
                std::str::from_utf8_unchecked(bytes)
            },
            Self::Heap(s) => s.as_str(),
        }
    }

    pub fn with_capacity(capacity: usize) -> Self {
        if capacity <= INLINE_CAP {
            Self::new()
        } else {
            Self::Heap(Box::new(String::with_capacity(capacity)))
        }
    }

    pub fn push_str(&mut self, string: &str) {
        match self {
            Self::Inline { len, data } => {
                let cur_len = *len as usize;
                let new_len = cur_len + string.len();

                if new_len <= INLINE_CAP {
                    for (dst, src) in data[cur_len..new_len].iter_mut().zip(string.as_bytes()) {
                        dst.write(*src);
                    }
                    *len = new_len as u8;
                } else {
                    let mut s = String::with_capacity(new_len);
                    s.push_str(self.as_str());
                    s.push_str(string);
                    *self = Self::Heap(Box::new(s));
                }
            }
            Self::Heap(s) => s.push_str(string),
        }
    }

    pub fn push(&mut self, c: char) {
        let mut tmp = [0u8; 4];
        self.push_str(c.encode_utf8(&mut tmp));
    }

    pub fn as_bytes(&self) -> &[u8] {
        self.as_str().as_bytes()
    }

    pub fn is_inline(&self) -> bool {
        matches!(self, Self::Inline { .. })
    }

    fn inline_from(s: &str) -> Self {
        debug_assert!(s.len() <= INLINE_CAP);
        let mut data = [MaybeUninit::<u8>::uninit(); INLINE_CAP];
        for (dst, src) in data.iter_mut().zip(s.as_bytes()) {
            dst.write(*src);
        }
        Self::Inline { len: s.len() as u8, data }
    }
}

impl Default for SmallString {
    fn default() -> Self {
        Self::new()
    }
}

impl From<&str> for SmallString {
    fn from(s: &str) -> Self {
        if s.len() <= INLINE_CAP {
            Self::inline_from(s)
        } else {
            Self::Heap(Box::new(s.to_owned()))
        }
    }
}

impl From<String> for SmallString {
    fn from(s: String) -> Self {
        if s.len() <= INLINE_CAP {
            Self::inline_from(&s)
        } else {
            Self::Heap(Box::new(s))
        }
    }
}

impl FromIterator<char> for SmallString {
    fn from_iter<I: IntoIterator<Item = char>>(iter: I) -> Self {
        let mut iter = iter.into_iter();
        let mut data = [MaybeUninit::<u8>::uninit(); INLINE_CAP];
        let mut len = 0usize;

        while let Some(c) = iter.next() {
            let mut tmp = [0u8; 4];
            let bytes = c.encode_utf8(&mut tmp).as_bytes();

            if len + bytes.len() > INLINE_CAP {
                // Overflow: spill what we have into a String and finish there.
                let mut s = String::with_capacity(len + bytes.len() + iter.size_hint().0);
                let so_far = Self::Inline { len: len as u8, data };
                s.push_str(so_far.as_str());
                s.push(c);
                s.extend(iter);
                return Self::Heap(Box::new(s));
            }

            for (dst, src) in data[len..].iter_mut().zip(bytes) {
                dst.write(*src);
            }
            len += bytes.len();
        }

        Self::Inline { len: len as u8, data }
    }
}

impl Deref for SmallString {
    type Target = str;
    fn deref(&self) -> &str {
        self.as_str()
    }
}

impl PartialEq for SmallString {
    fn eq(&self, other: &Self) -> bool {
        self.as_str() == other.as_str()
    }
}

impl Eq for SmallString {}

impl Hash for SmallString {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.as_str().hash(state);
    }
}

impl Borrow<str> for SmallString {
    fn borrow(&self) -> &str {
        self.as_str()
    }
}

impl From<SmallString> for SteelString {
    fn from(s: SmallString) -> Self {
        SteelString::from(s.as_str())
    }
}

impl fmt::Display for SmallString {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self.as_str(), f)
    }
}

impl fmt::Debug for SmallString {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(self.as_str(), f)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inline_and_heap() {
        let a = SmallString::from("hello");
        assert!(a.is_inline());
        assert_eq!(&*a, "hello");

        let b = SmallString::from("exactly15bytes!");
        assert!(b.is_inline());

        let c = SmallString::from("this is definitely longer than 15");
        assert!(!c.is_inline());

        let d: SmallString = "héllo wörld".chars().collect();
        assert_eq!(&*d, "héllo wörld");

        let e: SmallString = "this is definitely longer than 15".chars().collect();
        assert!(!e.is_inline());
        assert_eq!(&*e, "this is definitely longer than 15");
    }

    #[test]
    fn push_str_stays_inline_until_it_overflows() {
        let mut s = SmallString::new();
        s.push_str("exactly");
        assert!(s.is_inline());
        s.push_str("15bytes!"); // exactly 15 bytes together
        assert!(s.is_inline());
        assert_eq!(&*s, "exactly15bytes!");

        s.push_str("x"); // overflow → heap
        assert!(!s.is_inline());
        assert_eq!(&*s, "exactly15bytes!x");

        // Keeps appending after the spill.
        s.push_str("-more");
        assert_eq!(&*s, "exactly15bytes!x-more");
    }

    #[test]
    fn with_capacity_starts_empty() {
        let s = SmallString::with_capacity(4);
        assert!(s.is_inline());
        assert_eq!(&*s, "");

        let h = SmallString::with_capacity(64);
        assert!(!h.is_inline());
        assert_eq!(&*h, "");
    }

    #[test]
    fn eq_and_hash_ignore_representation() {
        use std::collections::hash_map::DefaultHasher;
        use std::hash::{Hash, Hasher};

        let inline = SmallString::from("short");
        let heap = SmallString::from("a much longer string that spills");

        assert_eq!(inline, SmallString::from("short"));
        assert_ne!(inline, heap);

        let hash = |s: &SmallString| {
            let mut h = DefaultHasher::new();
            s.hash(&mut h);
            h.finish()
        };
        assert_eq!(hash(&inline), hash(&SmallString::from("short")));

        // Same content via different representations hashes and compares
        // equal: an inline string and an explicitly heap-built one.
        let inline_form = SmallString::from("short");
        let heap_form = SmallString::Heap(Box::from(String::from("short")));
        assert!(inline_form.is_inline());
        assert!(!heap_form.is_inline());
        assert_eq!(inline_form, heap_form);
        assert_eq!(hash(&inline_form), hash(&heap_form));

        // Spilling preserves content: 7 + 8 = 15 stays inline, one more
        // byte spills.
        let mut spilled = SmallString::from("exactly");
        spilled.push_str("15bytes!");
        assert!(spilled.is_inline());
        spilled.push_str("!");
        assert!(!spilled.is_inline());
        assert_eq!(&*spilled, "exactly15bytes!!");
        assert_eq!(spilled, SmallString::from("exactly15bytes!!"));
    }

    #[test]
    fn as_bytes_round_trips() {
        let mut s = SmallString::new();
        s.push_str("héllo");
        assert_eq!(s.as_bytes(), "héllo".as_bytes());
    }
}