//! Products of matrices, for the library `learn`. The crate `matrixmultiply` does the work.

use std::sync::Mutex;

/// From this many multiplications on, other threads are worth it.
const LARGE: usize = 4_000_000;
/// Rows of the result that one thread works out at a time. The parts of a product don't depend on
/// how many threads there are, so its last digits don't either.
const PART: usize = 64;

/// How a matrix lies in a list: its rows after each other, or its columns if it is turned.
pub struct Matrix<'a> {
    pub data: &'a [f64],
    pub turned: bool,
}

/// `a` has `rows` rows and `inner` columns, `b` has `inner` rows and `cols` columns.
pub fn product(a: Matrix, b: Matrix, [rows, inner, cols]: [usize; 3], threads: usize) -> Option<Vec<f64>> {
    let fits = |m: &Matrix, x: usize, y: usize| x.checked_mul(y) == Some(m.data.len());
    if !fits(&a, rows, inner) || !fits(&b, inner, cols) {
        return None;
    }
    let mut out = vec![0.0; rows.checked_mul(cols).filter(|n| *n <= crate::runtime::MAX_ZEROS)?];
    if out.is_empty() || inner == 0 {
        return Some(out);
    }
    let steps = |m: &Matrix, x: usize, y: usize| if m.turned { (1, x as isize) } else { (y as isize, 1) };
    let ((a_row, a_col), (b_row, b_col)) = (steps(&a, rows, inner), steps(&b, inner, cols));
    let part = |first: usize, out: &mut [f64]| {
        let count = out.len() / cols;
        // The lengths were checked above, and `out` belongs to this thread alone.
        unsafe {
            let from = a.data.as_ptr().offset(first as isize * a_row);
            let (to, b) = (out.as_mut_ptr(), b.data.as_ptr());
            matrixmultiply::dgemm(count, inner, cols, 1.0, from, a_row, a_col, b, b_row, b_col, 0.0, to, cols as isize, 1);
        }
    };
    if out.len().saturating_mul(inner) < LARGE {
        part(0, &mut out);
        return Some(out);
    }
    let parts = Mutex::new(out.chunks_mut(PART * cols).enumerate());
    let work = || loop {
        let Some((i, out)) = parts.lock().expect("taking a part can't fail").next() else { return };
        part(i * PART, out);
    };
    std::thread::scope(|s| {
        for _ in 1..threads.min(rows.div_ceil(PART)) {
            s.spawn(work);
        }
        work();
    });
    Some(out)
}
