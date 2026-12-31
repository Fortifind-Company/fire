// The same library as fractal.c, in Rust:
//   rustc --crate-type cdylib -O fractal.rs

#[repr(C)]
pub struct View {
    x: f64,
    y: f64,
    width: f64,
}

/// # Safety
/// `out` must have room for `columns * rows` bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn fractal(view: &View, columns: i32, rows: i32, most: i32, out: *mut u8) {
    let out = unsafe { std::slice::from_raw_parts_mut(out, (columns * rows) as usize) };
    let step = view.width / columns as f64;
    for (i, to) in out.iter_mut().enumerate() {
        let (row, column) = (i as i32 / columns, i as i32 % columns);
        // Characters in a terminal are twice as high as wide.
        let cx = view.x + (column - columns / 2) as f64 * step;
        let cy = view.y + (row - rows / 2) as f64 * step * 2.0;
        let (mut x, mut y, mut n) = (0.0, 0.0, 0);
        while n < most && x * x + y * y < 4.0 {
            (x, y) = (x * x - y * y + cx, 2.0 * x * y + cy);
            n += 1;
        }
        *to = n as u8;
    }
}
