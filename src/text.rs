//! Texts: shared and counted like an `Rc<String>`, but in one piece of memory instead of two.

use std::alloc::{alloc, dealloc, handle_alloc_error, realloc, Layout};
use std::cell::Cell;
use std::hash::{BuildHasher, Hash, Hasher};
use std::ops::Deref;
use std::ptr::NonNull;
use std::sync::OnceLock;

/// `jit.rs` depends on the count being first, like in `Rc`.
pub struct Text(NonNull<Head>);

#[repr(C)]
struct Head {
    count: Cell<usize>,
    len: usize,
    /// How many bytes fit after this.
    room: usize,
    /// 0 when it isn't known yet. Maps need it for every search.
    hash: Cell<u64>,
}

fn layout(room: usize) -> Layout {
    let size = size_of::<Head>().checked_add(room).expect("texts fit in memory");
    Layout::from_size_align(size, align_of::<Head>()).expect("texts fit in memory")
}

impl Text {
    /// The text `s`, with space to grow to `room` bytes.
    fn with_room(s: &str, room: usize) -> Text {
        debug_assert!(room >= s.len());
        let layout = layout(room);
        unsafe {
            let p = alloc(layout);
            let Some(head) = NonNull::new(p.cast::<Head>()) else { handle_alloc_error(layout) };
            head.write(Head { count: Cell::new(1), len: s.len(), room, hash: Cell::new(0) });
            std::ptr::copy_nonoverlapping(s.as_ptr(), p.add(size_of::<Head>()), s.len());
            Text(head)
        }
    }

    fn head(&self) -> &Head {
        unsafe { self.0.as_ref() }
    }

    fn bytes(&self) -> *mut u8 {
        unsafe { self.0.as_ptr().cast::<u8>().add(size_of::<Head>()) }
    }

    pub fn as_str(&self) -> &str {
        unsafe { std::str::from_utf8_unchecked(std::slice::from_raw_parts(self.bytes(), self.head().len)) }
    }

    /// Makes sure that nothing else shares this.
    pub fn own(&mut self) {
        if self.head().count.get() != 1 {
            *self = Text::from(self.as_str());
        }
    }

    pub fn push_str(&mut self, more: &str) {
        let len = self.head().len.checked_add(more.len()).expect("texts fit in memory");
        if self.head().count.get() != 1 {
            *self = Text::with_room(self, len);
        } else if self.head().room < len {
            // Doubling keeps many small additions fast.
            let room = len.max(self.head().room.saturating_mul(2)).max(32);
            unsafe {
                let p = realloc(self.0.as_ptr().cast(), layout(self.head().room), layout(room).size());
                let Some(head) = NonNull::new(p.cast::<Head>()) else { handle_alloc_error(layout(room)) };
                self.0 = head;
                self.0.as_mut().room = room;
            }
        }
        unsafe {
            std::ptr::copy_nonoverlapping(more.as_ptr(), self.bytes().add(self.head().len), more.len());
            let head = self.0.as_mut();
            head.len = len;
            head.hash.set(0);
        }
    }

    fn hash_once(&self) -> u64 {
        // Every run has another secret, so nobody can choose keys that are slow to find.
        static SECRET: OnceLock<foldhash::quality::RandomState> = OnceLock::new();
        let known = self.head().hash.get();
        if known != 0 {
            return known;
        }
        let hash = SECRET.get_or_init(Default::default).hash_one(self.as_str()).max(1);
        self.head().hash.set(hash);
        hash
    }

    /// Whether these are the same text, for texts that need their hash anyway.
    pub fn same_key(&self, other: &Text) -> bool {
        self.0 == other.0 || (self.hash_once() == other.hash_once() && self.as_str() == other.as_str())
    }
}

impl From<&str> for Text {
    fn from(s: &str) -> Text {
        Text::with_room(s, s.len())
    }
}

impl From<String> for Text {
    fn from(s: String) -> Text {
        Text::from(s.as_str())
    }
}

impl Deref for Text {
    type Target = str;
    fn deref(&self) -> &str {
        self.as_str()
    }
}

impl Clone for Text {
    fn clone(&self) -> Text {
        let count = &self.head().count;
        count.set(count.get() + 1);
        Text(self.0)
    }
}

impl Drop for Text {
    fn drop(&mut self) {
        let count = self.head().count.get();
        self.head().count.set(count - 1);
        if count == 1 {
            unsafe { dealloc(self.0.as_ptr().cast(), layout(self.head().room)) }
        }
    }
}

impl PartialEq for Text {
    fn eq(&self, other: &Text) -> bool {
        self.0 == other.0 || self.as_str() == other.as_str()
    }
}

impl Eq for Text {}

impl Hash for Text {
    fn hash<H: Hasher>(&self, h: &mut H) {
        h.write_u64(self.hash_once());
    }
}

impl std::fmt::Debug for Text {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        self.as_str().fmt(f)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grows_and_shares() {
        let mut a = Text::from("");
        let mut plain = String::new();
        for i in 0..200 {
            let before = a.clone();
            a.push_str(&i.to_string());
            assert_eq!(before.as_str(), plain);
            plain.push_str(&i.to_string());
            assert_eq!(a.as_str(), plain);
        }
        for i in 0..200 {
            a.push_str(&i.to_string());
            plain.push_str(&i.to_string());
        }
        assert_eq!(a.as_str(), plain);
        let same = Text::from(plain);
        assert!(a == same && a.same_key(&same));
        let twice = a.clone();
        a.push_str(&twice);
        assert_eq!(a.len(), 2 * twice.len());
        assert!(!a.same_key(&twice) && a != twice);
    }
}
