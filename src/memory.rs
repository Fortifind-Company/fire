//! The allocator. Programs make and drop small values all the time, so the threads that run them
//! keep some of the small blocks they free and give them out again. Large lists have blocks that can
//! grow where they are, see `large`. The rest is up to mimalloc.

use mimalloc::MiMalloc;
use std::alloc::{GlobalAlloc, Layout};
use std::cell::Cell;
use std::marker::PhantomData;
use std::ptr::null_mut;

pub struct Memory;

/// Blocks have a multiple of this many bytes, which is also how they are aligned.
const STEP: usize = 16;
const SIZES: usize = 8;
/// How many free blocks of each size a thread keeps.
const MOST: usize = 4096;
/// What free blocks are filled with in debug builds.
const FREED: u8 = 0xdd;

/// Free blocks of one size. Each starts with the address of the next one.
struct Free {
    first: Cell<*mut u8>,
    count: Cell<usize>,
    /// 0 for threads that don't keep any.
    most: Cell<usize>,
}

impl Free {
    const NONE: Free = Free { first: Cell::new(null_mut()), count: Cell::new(0), most: Cell::new(0) };

    #[inline]
    unsafe fn take(&self, i: usize) -> *mut u8 {
        let p = self.first.get();
        if !p.is_null() {
            if cfg!(debug_assertions) {
                check(p, i);
            }
            self.first.set(p.cast::<*mut u8>().read());
            self.count.set(self.count.get() - 1);
        }
        p
    }

    #[inline]
    unsafe fn put(&self, p: *mut u8, i: usize) -> bool {
        let fits = self.count.get() < self.most.get();
        if fits {
            p.cast::<*mut u8>().write(self.first.get());
            if cfg!(debug_assertions) {
                mark(p, i);
            }
            self.first.set(p);
            self.count.set(self.count.get() + 1);
        }
        fits
    }
}

/// Fills a free block, for `check`.
unsafe fn mark(p: *mut u8, i: usize) {
    p.add(8).cast::<usize>().write(!p.cast::<usize>().read());
    p.add(STEP).write_bytes(FREED, i * STEP);
}

/// Finds out whether something wrote to a block after freeing it.
unsafe fn check(p: *mut u8, i: usize) {
    let next = p.cast::<[usize; 2]>().read();
    let rest = std::slice::from_raw_parts(p.add(STEP), i * STEP);
    if next[0] != !next[1] || rest.iter().any(|b| *b != FREED) {
        eprintln!("a freed block of {} bytes was changed: {next:x?} {rest:x?}", (i + 1) * STEP);
        std::process::abort();
    }
}

thread_local! {
    static FREE: [Free; SIZES] = const { [Free::NONE; SIZES] };
}

/// While this exists, its thread keeps the small blocks it frees. Then they are given back, so it
/// must be the last thing that the thread drops.
pub struct Kept(PhantomData<*mut u8>);

pub fn keep() -> Kept {
    FREE.with(|free| free.iter().for_each(|f| f.most.set(MOST)));
    Kept(PhantomData)
}

impl Drop for Kept {
    fn drop(&mut self) {
        FREE.with(|free| {
            for (i, f) in free.iter().enumerate() {
                f.most.set(0);
                loop {
                    let p = unsafe { f.take(i) };
                    if p.is_null() {
                        break;
                    }
                    unsafe { MiMalloc.dealloc(p, whole(i)) }
                }
            }
        });
    }
}

/// Which of the sizes this is, if it is a small one.
#[inline]
fn size(layout: Layout) -> Option<usize> {
    let i = layout.size().wrapping_sub(1) / STEP;
    (i < SIZES && layout.align() <= STEP).then_some(i)
}

fn whole(i: usize) -> Layout {
    unsafe { Layout::from_size_align_unchecked((i + 1) * STEP, STEP) }
}

unsafe impl GlobalAlloc for Memory {
    #[inline]
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let Some(i) = size(layout) else {
            return if large::is(layout) { large::alloc(layout.size(), false) } else { MiMalloc.alloc(layout) };
        };
        match FREE.try_with(|free| free[i].take(i)) {
            Ok(p) if !p.is_null() => p,
            _ => MiMalloc.alloc(whole(i)),
        }
    }

    #[inline]
    unsafe fn dealloc(&self, p: *mut u8, layout: Layout) {
        let Some(i) = size(layout) else {
            return if large::is(layout) { large::free(p) } else { MiMalloc.dealloc(p, layout) };
        };
        if FREE.try_with(|free| free[i].put(p, i)) != Ok(true) {
            MiMalloc.dealloc(p, whole(i));
        }
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        if large::is(layout) {
            return large::alloc(layout.size(), true);
        }
        if size(layout).is_none() {
            return MiMalloc.alloc_zeroed(layout);
        }
        let p = self.alloc(layout);
        if !p.is_null() {
            p.write_bytes(0, layout.size());
        }
        p
    }

    unsafe fn realloc(&self, p: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        let new = Layout::from_size_align_unchecked(new_size, layout.align());
        let both = (large::is(layout), large::is(new));
        if both == (true, true) && large::resize(p, new_size) {
            return p;
        }
        match (size(layout), size(new)) {
            (None, None) if both == (false, false) => MiMalloc.realloc(p, layout, new_size),
            (Some(a), Some(b)) if a == b => p,
            _ => {
                let to = self.alloc(new);
                if !to.is_null() {
                    std::ptr::copy_nonoverlapping(p, to, layout.size().min(new_size));
                    self.dealloc(p, layout);
                }
                to
            }
        }
    }
}

/// Large blocks. Each one has a range of addresses with room to grow, so that a list that gets longer
/// is not copied again and again. Getting memory from Windows takes about as long as filling it, so
/// some of the blocks that were freed last are kept.
#[cfg(windows)]
mod large {
    use std::alloc::Layout;
    use std::ffi::c_void;
    use std::ptr::{null, null_mut};
    use std::sync::Mutex;

    const LEAST: usize = 4 << 20;
    /// How much memory the kept blocks have together.
    const MOST_KEPT: usize = 192 << 20;
    /// The start of a block is for its `Block`.
    const HEAD: usize = 64;
    const PAGE: usize = 4096;
    const COMMIT: u32 = 0x1000;
    const RESERVE: u32 = 0x2000;
    const DECOMMIT: u32 = 0x4000;
    const RELEASE: u32 = 0x8000;
    const READ_WRITE: u32 = 4;

    #[link(name = "kernel32")]
    extern "system" {
        fn VirtualAlloc(at: *const c_void, size: usize, kind: u32, protect: u32) -> *mut c_void;
        fn VirtualFree(at: *mut c_void, size: usize, kind: u32) -> i32;
    }

    #[derive(Clone, Copy)]
    struct Block {
        start: *mut u8,
        /// How many bytes it can get, and how many it has.
        room: usize,
        size: usize,
    }

    unsafe impl Send for Block {}

    static KEPT: Mutex<[Option<Block>; 4]> = Mutex::new([None; 4]);

    #[inline]
    pub fn is(layout: Layout) -> bool {
        layout.size() >= LEAST && layout.align() <= HEAD
    }

    /// With the start of the block, in whole pages.
    fn pages(size: usize) -> Option<usize> {
        Some(size.checked_add(HEAD + PAGE - 1)? & !(PAGE - 1))
    }

    impl Block {
        unsafe fn new(size: usize) -> Option<Block> {
            // Addresses cost nothing, but there may be no range that is so long.
            for times in [8, 1] {
                let Some(room) = size.checked_mul(times) else { continue };
                let start = VirtualAlloc(null(), room, RESERVE, READ_WRITE).cast::<u8>();
                if !start.is_null() {
                    let mut b = Block { start, room, size: 0 };
                    if b.set_size(size) {
                        return Some(b);
                    }
                    b.release();
                }
            }
            None
        }

        /// Gets more memory, or gives back what is too much.
        unsafe fn set_size(&mut self, size: usize) -> bool {
            if size > self.room {
                return false;
            }
            if size > self.size {
                let more = VirtualAlloc(self.start.add(self.size).cast(), size - self.size, COMMIT, READ_WRITE);
                if more.is_null() {
                    return false;
                }
                self.size = size;
            } else if size < self.size / 2 && VirtualFree(self.start.add(size).cast(), self.size - size, DECOMMIT) != 0 {
                self.size = size;
            }
            self.start.cast::<Block>().write(*self);
            true
        }

        unsafe fn release(self) {
            VirtualFree(self.start.cast(), 0, RELEASE);
        }
    }

    pub unsafe fn alloc(size: usize, zeroed: bool) -> *mut u8 {
        let Some(needed) = pages(size) else { return null_mut() };
        // The smallest one that is large enough, or else the largest one.
        let kept = {
            let mut kept = KEPT.lock().unwrap_or_else(|e| e.into_inner());
            let best = (0..kept.len())
                .filter(|i| kept[*i].is_some_and(|b| b.room >= needed))
                .min_by_key(|i| kept[*i].map(|b| (b.size < needed, b.size.abs_diff(needed))));
            best.and_then(|i| kept[i].take())
        };
        if let Some(mut b) = kept {
            let used = b.size.min(needed);
            if b.set_size(needed) {
                let p = b.start.add(HEAD);
                if zeroed {
                    p.write_bytes(0, used - HEAD);
                }
                return p;
            }
            b.release();
        }
        // None fits, so the program needs its memory for something else now.
        give_back();
        Block::new(needed).map_or(null_mut(), |b| b.start.add(HEAD))
    }

    fn give_back() {
        let kept = std::mem::replace(&mut *KEPT.lock().unwrap_or_else(|e| e.into_inner()), [None; 4]);
        kept.into_iter().flatten().for_each(|b| unsafe { b.release() });
    }

    pub unsafe fn free(p: *mut u8) {
        let b = p.sub(HEAD).cast::<Block>().read();
        let mut out = [None; 4];
        if b.size <= MOST_KEPT {
            let mut kept = KEPT.lock().unwrap_or_else(|e| e.into_inner());
            // The last one is the newest.
            let mut all = b.size;
            for i in (0..kept.len()).rev() {
                all += kept[i].map_or(0, |b| b.size);
                if all > MOST_KEPT {
                    out[i] = kept[i].take();
                }
            }
            match kept.iter().position(|b| b.is_none()) {
                Some(free) => kept[free..].rotate_left(1),
                None => {
                    out[0] = kept[0].take();
                    kept.rotate_left(1);
                }
            }
            kept[3] = Some(b);
        } else {
            out[0] = Some(b);
        }
        out.into_iter().flatten().for_each(|b| b.release());
    }

    /// Makes a block larger or smaller where it is, if there is room.
    pub unsafe fn resize(p: *mut u8, size: usize) -> bool {
        let mut b = p.sub(HEAD).cast::<Block>().read();
        pages(size).is_some_and(|size| b.set_size(size))
    }

    #[cfg(test)]
    pub fn kept() -> usize {
        KEPT.lock().unwrap().iter().flatten().map(|b| b.size).sum()
    }
}

#[cfg(not(windows))]
mod large {
    use std::alloc::Layout;

    pub fn is(_: Layout) -> bool {
        false
    }

    pub unsafe fn alloc(_: usize, _: bool) -> *mut u8 {
        std::ptr::null_mut()
    }

    pub unsafe fn free(_: *mut u8) {}

    pub unsafe fn resize(_: *mut u8, _: usize) -> bool {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    #[test]
    fn large_blocks() {
        let sum = |l: &[u64]| l.iter().sum::<u64>();
        // Growing keeps the items, and mostly the place.
        let mut l: Vec<u64> = vec![];
        let mut places = vec![];
        for i in 0..6_000_000 {
            l.push(i);
            if l.capacity() >= 1 << 20 && places.last() != Some(&l.as_ptr()) {
                places.push(l.as_ptr());
            }
        }
        assert_eq!(sum(&l), 5_999_999 * 3_000_000);
        assert!(places.len() <= 2, "moved {} times", places.len());
        l.truncate(1_000_000);
        l.shrink_to_fit();
        assert_eq!(sum(&l), 999_999 * 500_000);
        l.truncate(10);
        l.shrink_to_fit();
        assert_eq!(l, (0..10).collect::<Vec<u64>>());
        // A used block is empty again when it should be.
        for size in [700_000, 5_000_000, 600_000, 3_000_000, 20_000_000] {
            drop(vec![u64::MAX; size]);
            assert!(vec![0u64; size + 1000].iter().all(|x| *x == 0));
        }
        // From several threads, more than what is kept.
        std::thread::scope(|s| {
            for t in 0..4u64 {
                s.spawn(move || {
                    for size in [1_000_000, 9_000_000, 2_000_000, 600_000] {
                        let lists: Vec<Vec<u64>> = (0..3).map(|i| vec![t * 10 + i; size]).collect();
                        assert!(lists.iter().zip(0..).all(|(l, i)| l.iter().all(|x| *x == t * 10 + i)));
                    }
                });
            }
        });
        assert!(large::kept() <= 192 << 20);
    }

    #[test]
    fn gives_blocks_back() {
        let count = || FREE.with(|free| free.iter().map(|f| f.count.get()).sum::<usize>());
        std::thread::spawn(move || {
            drop(vec![1u8; 40]);
            assert_eq!(count(), 0);
            let kept = keep();
            let blocks: Vec<Vec<u8>> = (0..5000).map(|i| vec![i as u8; 40]).collect();
            assert!(blocks.iter().enumerate().all(|(i, b)| b[..] == [i as u8; 40]));
            drop(blocks);
            assert!(count() >= MOST);
            let again: Vec<Vec<u8>> = (0..5000).map(|i| vec![i as u8; 33]).collect();
            assert!(again.iter().enumerate().all(|(i, b)| b[..] == [i as u8; 33]));
            drop(again);
            drop(kept);
            assert_eq!(count(), 0);
            drop(vec![1u8; 40]);
            assert_eq!(count(), 0);
        })
        .join()
        .expect("the thread finishes");
    }
}
