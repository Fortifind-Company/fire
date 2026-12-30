//! The allocator. Programs make and drop small values all the time, so each thread keeps some of
//! the small blocks it frees and gives them out again. The rest is up to mimalloc.

use mimalloc::MiMalloc;
use std::alloc::{GlobalAlloc, Layout};
use std::cell::Cell;
use std::ptr::null_mut;

pub struct Memory;

/// Blocks have a multiple of this many bytes, which is also how they are aligned.
const STEP: usize = 16;
const SIZES: usize = 8;
/// How many free blocks of each size a thread keeps.
const MOST: usize = 4096;

/// Free blocks of one size. Each starts with the address of the next one.
struct Free {
    first: Cell<*mut u8>,
    count: Cell<usize>,
}

thread_local! {
    static FREE: [Free; SIZES] = const { [const { Free { first: Cell::new(null_mut()), count: Cell::new(0) } }; SIZES] };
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
        let kept = FREE.try_with(|free| {
            let p = free[i].first.get();
            if !p.is_null() {
                free[i].first.set(p.cast::<*mut u8>().read());
                free[i].count.set(free[i].count.get() - 1);
            }
            p
        });
        match kept {
            Ok(p) if !p.is_null() => p,
            _ => MiMalloc.alloc(whole(i)),
        }
    }

    #[inline]
    unsafe fn dealloc(&self, p: *mut u8, layout: Layout) {
        let Some(i) = size(layout) else { return MiMalloc.dealloc(p, layout) };
        let kept = FREE.try_with(|free| {
            let fits = free[i].count.get() < MOST;
            if fits {
                p.cast::<*mut u8>().write(free[i].first.get());
                free[i].first.set(p);
                free[i].count.set(free[i].count.get() + 1);
            }
            fits
        });
        if kept != Ok(true) {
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
