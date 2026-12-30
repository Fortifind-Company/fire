//! The allocator. Programs make and drop small values all the time, so the threads that run them
//! keep some of the small blocks they free and give them out again. The rest is up to mimalloc.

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
        let Some(i) = size(layout) else { return MiMalloc.alloc(layout) };
        match FREE.try_with(|free| free[i].take(i)) {
            Ok(p) if !p.is_null() => p,
            _ => MiMalloc.alloc(whole(i)),
        }
    }

    #[inline]
    unsafe fn dealloc(&self, p: *mut u8, layout: Layout) {
        let Some(i) = size(layout) else { return MiMalloc.dealloc(p, layout) };
        if FREE.try_with(|free| free[i].put(p, i)) != Ok(true) {
            MiMalloc.dealloc(p, whole(i));
        }
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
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
        match (size(layout), size(new)) {
            (None, None) => MiMalloc.realloc(p, layout, new_size),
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

#[cfg(test)]
mod tests {
    use super::*;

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
