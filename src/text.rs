//! Texts: shared and counted like an `Rc<String>`, but in one piece of memory instead of two.

use std::alloc::{alloc, dealloc, handle_alloc_error, realloc, Layout};
use std::cell::Cell;
use std::hash::{BuildHasher, Hash, Hasher};
use std::mem::{offset_of, MaybeUninit};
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

/// Copies `len` bytes. Calling `memcpy` takes longer than copying a few bytes.
#[inline]
unsafe fn copy(from: *const u8, to: *mut u8, len: usize) {
    macro_rules! ends {
        ($t:ty) => {{
            // The two parts overlap when there are fewer bytes.
            let last = len - size_of::<$t>();
            let (a, b) = (from.cast::<$t>().read_unaligned(), from.add(last).cast::<$t>().read_unaligned());
            to.cast::<$t>().write_unaligned(a);
            to.add(last).cast::<$t>().write_unaligned(b);
        }};
    }
    match len {
        0 => {}
        1 => *to = *from,
        2..=3 => ends!(u16),
        4..=7 => ends!(u32),
        8..=16 => ends!(u64),
        17..=32 => ends!(u128),
        _ => std::ptr::copy_nonoverlapping(from, to, len),
    }
}

/// Whether two texts have the same bytes, which is as short as `copy`.
#[inline]
fn same(a: &str, b: &str) -> bool {
    let len = a.len();
    if len != b.len() {
        return false;
    }
    let (p, q) = (a.as_ptr(), b.as_ptr());
    macro_rules! ends {
        ($t:ty) => {{
            let last = len - size_of::<$t>();
            unsafe {
                p.cast::<$t>().read_unaligned() == q.cast::<$t>().read_unaligned()
                    && p.add(last).cast::<$t>().read_unaligned() == q.add(last).cast::<$t>().read_unaligned()
            }
        }};
    }
    match len {
        2..=3 => ends!(u16),
        4..=7 => ends!(u32),
        8..=16 => ends!(u64),
        _ => a.as_bytes() == b.as_bytes(),
    }
}

/// Where a short text is put together, from its end to its start: that is how the digits of a
/// number come.
pub struct Short {
    bytes: [MaybeUninit<u8>; Short::ROOM],
    start: usize,
}

const DIGITS: [[u8; 2]; 100] = {
    let mut all = [[0; 2]; 100];
    let mut i = 0;
    while i < 100 {
        all[i] = [b'0' + i as u8 / 10, b'0' + i as u8 % 10];
        i += 1;
    }
    all
};

impl Short {
    const ROOM: usize = 112;

    #[inline]
    pub fn new() -> Short {
        Short { bytes: [const { MaybeUninit::uninit() }; Short::ROOM], start: Short::ROOM }
    }

    fn put(&mut self, bytes: &[u8]) {
        self.start -= bytes.len();
        let room = &mut self.bytes[self.start..][..bytes.len()];
        unsafe { copy(bytes.as_ptr(), room.as_mut_ptr().cast(), bytes.len()) }
    }

    /// Puts a text before the others. False if it doesn't fit.
    #[inline]
    pub fn text(&mut self, s: &str) -> bool {
        let fits = s.len() <= self.start;
        if fits {
            self.put(s.as_bytes());
        }
        fits
    }

    /// The same for a number.
    #[inline]
    pub fn int(&mut self, i: i64) -> bool {
        // The smallest one has 19 digits and a sign.
        if self.start < 20 {
            return false;
        }
        let mut left = i.unsigned_abs();
        while left >= 100 {
            self.put(&DIGITS[(left % 100) as usize]);
            left /= 100;
        }
        if left >= 10 {
            self.put(&DIGITS[left as usize]);
        } else {
            self.put(&[b'0' + left as u8]);
        }
        if i < 0 {
            self.put(b"-");
        }
        true
    }

    #[inline]
    pub fn as_str(&self) -> &str {
        let used = &self.bytes[self.start..];
        // Only whole texts and digits were put there.
        unsafe { std::str::from_utf8_unchecked(std::slice::from_raw_parts(used.as_ptr().cast(), used.len())) }
    }
}

fn layout(room: usize) -> Layout {
    let size = size_of::<Head>().checked_add(room).expect("texts fit in memory");
    Layout::from_size_align(size, align_of::<Head>()).expect("texts fit in memory")
}

impl Text {
    /// Where the parts are. The count is at 0.
    pub const LEN: i32 = offset_of!(Head, len) as i32;
    pub const ROOM: i32 = offset_of!(Head, room) as i32;
    pub const HASH: i32 = offset_of!(Head, hash) as i32;
    pub const BYTES: i32 = size_of::<Head>() as i32;

    /// The text `s`, with space to grow to `room` bytes.
    fn with_room(s: &str, room: usize) -> Text {
        debug_assert!(room >= s.len());
        let layout = layout(room);
        unsafe {
            let p = alloc(layout);
            let Some(head) = NonNull::new(p.cast::<Head>()) else { handle_alloc_error(layout) };
            head.write(Head { count: Cell::new(1), len: s.len(), room, hash: Cell::new(0) });
            copy(s.as_ptr(), p.add(size_of::<Head>()), s.len());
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
            copy(more.as_ptr(), self.bytes().add(self.head().len), more.len());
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
        self.0 == other.0 || (self.hash_once() == other.hash_once() && same(self, other))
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
        self.0 == other.0 || same(self, other)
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
    fn puts_short_texts_together() {
        let long = "äbcdefghijklmnopqrstuvwxyz0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ";
        for len in (0..long.len()).filter(|i| long.is_char_boundary(*i)) {
            let part = &long[..len];
            for i in [0, 7, -7, 10, 99, 100, 12345, -100, i64::MAX, i64::MIN] {
                let mut short = Short::new();
                assert!(short.text("!") && short.int(i) && short.text(part));
                assert_eq!(short.as_str(), format!("{part}{i}!"));
                let text = Text::from(short.as_str());
                assert!(text == Text::from(format!("{part}{i}!")) && text != Text::from(format!("{part}{i}?")));
                assert!(text != Text::from(format!("?{i}{part}")));
            }
        }
        let mut short = Short::new();
        assert!(short.text(long) && !short.text(long) && short.int(i64::MIN) && short.int(i64::MIN) && !short.int(1));
        assert_eq!(short.as_str(), format!("{0}{0}{long}", i64::MIN));
    }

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
