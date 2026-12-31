//! A library for the tests, with every form that values can have in C.

use std::ffi::{c_char, CStr};

#[repr(C)] pub struct S1 { a: u8 }
#[repr(C)] pub struct S3 { a: u8, b: u8, c: u8 }
#[repr(C)] pub struct S4 { a: i16, b: i16 }
#[repr(C)] #[derive(Clone, Copy)] pub struct S8 { x: f32, y: f32 }
#[repr(C)] pub struct S24 { x: f64, y: f64, z: f64 }
#[repr(C)] pub struct Mixed { kind: u8, size: f64, name: [u8; 8], marks: [i32; 3], at: S8, label: *const c_char }

#[unsafe(no_mangle)] pub extern "C" fn s1(v: S1) -> S1 { S1 { a: v.a + 1 } }
#[unsafe(no_mangle)] pub extern "C" fn s3(x: i32, v: S3) -> S3 { S3 { a: v.c, b: v.b, c: v.a + x as u8 } }
#[unsafe(no_mangle)] pub extern "C" fn s4(v: S4) -> S4 { S4 { a: v.b, b: v.a } }
#[unsafe(no_mangle)] pub extern "C" fn s8(v: S8, k: f32) -> S8 { S8 { x: v.x * k, y: v.y * k } }
#[unsafe(no_mangle)] pub extern "C" fn s24(v: S24, k: f64) -> S24 { S24 { x: v.x * k, y: v.y * k, z: v.z * k } }

#[unsafe(no_mangle)] pub extern "C" fn mixed_size() -> usize { size_of::<Mixed>() }
#[unsafe(no_mangle)] pub unsafe extern "C" fn mixed_sum(m: &Mixed) -> f64 {
    let label = unsafe { CStr::from_ptr(m.label) }.to_bytes().len();
    m.kind as f64 + m.size + m.marks.iter().sum::<i32>() as f64 + (m.at.x + m.at.y) as f64 + label as f64 + m.name[0] as f64
}
#[unsafe(no_mangle)] pub extern "C" fn mixed_fill(m: &mut Mixed) {
    *m = Mixed { kind: 200, size: 1.5, name: *b"fire\0\0\0\0", marks: [0, -7, 0], at: S8 { x: 0.0, y: 2.5 }, label: c"from C".as_ptr() };
}

#[unsafe(no_mangle)]
pub extern "C" fn many(a: i8, b: u8, c: i16, d: u16, e: i32, f: u32, g: i64, h: f32, i: f64, j: bool) -> f64 {
    a as f64 + b as f64 + c as f64 + d as f64 + e as f64 + f as f64 + g as f64 + h as f64 + i + if j { 1000.0 } else { 0.0 }
}
#[unsafe(no_mangle)] pub extern "C" fn i8_of(x: i32) -> i8 { x as i8 }
#[unsafe(no_mangle)] pub extern "C" fn u8_of(x: i32) -> u8 { x as u8 }
#[unsafe(no_mangle)] pub extern "C" fn i16_of(x: i32) -> i16 { x as i16 }
#[unsafe(no_mangle)] pub extern "C" fn u16_of(x: i32) -> u16 { x as u16 }
#[unsafe(no_mangle)] pub extern "C" fn u32_of(x: i32) -> u32 { x as u32 }
#[unsafe(no_mangle)] pub extern "C" fn same(x: u64) -> u64 { x }
#[unsafe(no_mangle)] pub extern "C" fn half(x: f32) -> f32 { x / 2.0 }
#[unsafe(no_mangle)] pub extern "C" fn flip(x: bool) -> bool { !x }

#[unsafe(no_mangle)] pub extern "C" fn name_of(i: i32) -> *const c_char {
    [c"zero".as_ptr(), c"one".as_ptr()].get(i as usize).copied().unwrap_or(std::ptr::null())
}
#[unsafe(no_mangle)] pub extern "C" fn wide_name() -> *const u16 { const NAME: [u16; 4] = [0x66, 0xFC, 0x6E, 0]; NAME.as_ptr() }
#[unsafe(no_mangle)] pub extern "C" fn nowhere(real: bool) -> *const u8 { if real { b"x".as_ptr() } else { std::ptr::null() } }
#[unsafe(no_mangle)] pub unsafe extern "C" fn total(words: *const *const c_char, n: i32) -> i32 {
    (0..n as usize).map(|i| unsafe { CStr::from_ptr(*words.add(i)) }.to_bytes().len() as i32).sum()
}
#[unsafe(no_mangle)] pub unsafe extern "C" fn sum_points(p: *const S8, n: i32) -> f64 {
    (0..n as usize).map(|i| unsafe { *p.add(i) }).map(|p| (p.x + p.y) as f64).sum()
}
#[unsafe(no_mangle)] pub unsafe extern "C" fn grow(p: *mut S8, n: i32) { for i in 0..n as usize { unsafe { (*p.add(i)).x += 1.0 } } }
#[unsafe(no_mangle)] pub unsafe extern "C" fn fill(to: *mut u8, n: i32, with: u8) { unsafe { to.write_bytes(with, n as usize) } }
#[unsafe(no_mangle)] pub unsafe extern "C" fn doubled(to: *mut f64, n: i32) { for i in 0..n as usize { unsafe { *to.add(i) *= 2.0 } } }
#[unsafe(no_mangle)] pub extern "C" fn next(n: Option<&mut i32>) -> i32 { match n { Some(n) => { *n += 1; *n } None => -1 } }
#[unsafe(no_mangle)] pub extern "C" fn swap(a: &mut i32, b: &mut i32) { std::mem::swap(a, b) }

type Each = extern "C" fn(i32, f64, *const c_char) -> f64;
#[unsafe(no_mangle)] pub extern "C" fn visit(n: i32, f: Each) -> f64 { (0..n).map(|i| f(i, i as f64 / 2.0, c"cb".as_ptr())).sum() }
static KEPT: std::sync::Mutex<Option<Each>> = std::sync::Mutex::new(None);
#[unsafe(no_mangle)] pub extern "C" fn keep(f: Option<Each>) { *KEPT.lock().unwrap() = f; }
#[unsafe(no_mangle)] pub extern "C" fn use_kept() -> f64 { let f = *KEPT.lock().unwrap(); f.map_or(-1.0, |f| f(7, 1.0, c"kept".as_ptr())) }
#[unsafe(no_mangle)] pub extern "C" fn on_thread(f: extern "C" fn(i32) -> i32) -> i32 { std::thread::spawn(move || f(5)).join().unwrap() }

#[unsafe(no_mangle)] pub unsafe extern "C" fn peek(at: *const i32) -> i32 { unsafe { at.read_volatile() } }
#[unsafe(no_mangle)] pub extern "C" fn plain_name() {}
#[unsafe(export_name = "?plus@@YAHH@Z")] pub extern "C" fn plus(x: i32) -> i32 { x + 1 }

#[repr(C)] pub struct Op { run: Option<extern "C" fn(i32) -> i32>, on: bool, name: *const u16, at: *const S8, pairs: [S4; 2] }
#[unsafe(no_mangle)] pub unsafe extern "C" fn apply(op: &Op, x: i32) -> i32 {
    let Some(run) = op.run else { return -1 };
    let first = if op.name.is_null() { 0 } else { unsafe { *op.name as i32 } };
    let at = if op.at.is_null() { 0 } else { unsafe { (*op.at).x as i32 } };
    run(x) + if op.on { 1000 } else { 0 } + first + at + (op.pairs[1].b as i32)
}
#[unsafe(no_mangle)] pub extern "C" fn turn(op: &mut Op) { op.on = !op.on; op.pairs[0].a += 1; }
#[unsafe(no_mangle)] pub extern "C" fn twice(n: i32) -> i32 { n * 2 }
#[unsafe(no_mangle)] pub extern "C" fn put_twice(op: &mut Op) { op.run = Some(twice); }
#[unsafe(no_mangle)] pub extern "C" fn first_of(pair: *const [S4; 2]) -> *const S4 { if pair.is_null() { std::ptr::null() } else { pair.cast() } }
