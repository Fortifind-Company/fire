// The same work as rust.fire. Fire stops when a whole number gets too large; Rust with `-O` doesn't look.
// `black_box` keeps the compiler from working out results before the program runs.
use std::collections::HashMap;
use std::hint::black_box;
use std::time::Instant;

#[derive(Clone, Copy)]
struct Body {
    x: f64,
    v: f64,
}

fn fib(n: i64) -> i64 {
    if n < 2 { n } else { fib(n - 1) + fib(n - 2) }
}

fn sieve(size: usize) -> i64 {
    let mut open = vec![true];
    while open.len() < size {
        open.extend_from_within(..);
    }
    let mut count = 0;
    for i in 2..size {
        if open[i] {
            count += 1;
            let mut j = i * i;
            while j < size {
                open[j] = false;
                j += i;
            }
        }
    }
    count
}

fn lists(size: i64) -> i64 {
    let mut nums = Vec::new();
    for i in 0..size {
        nums.push(i);
    }
    // One list after the other, as in Fire.
    let tripled: Vec<i64> = nums.iter().map(|x| x * 3).collect();
    let even: Vec<i64> = tripled.into_iter().filter(|x| x % 2 == 0).collect();
    even.iter().sum()
}

fn words(size: i64) -> i64 {
    let mut counts: HashMap<String, i64> = HashMap::new();
    for i in 0..size {
        *counts.entry(format!("w{}", i % 1000)).or_insert(0) += 1;
    }
    counts["w7"]
}

fn step(b: Body, dt: f64) -> Body {
    Body { x: b.x + b.v * dt, v: b.v - b.x * dt }
}

fn structs(size: i64) -> i64 {
    let mut body = Body { x: 1.0, v: 0.0 };
    for _ in 0..size {
        body = step(body, 0.00001);
    }
    (body.x * 1000.0) as i64
}

fn floats(size: i64) -> i64 {
    let mut sum = 0.0;
    for i in 1..size {
        sum += 1.0 / i as f64;
    }
    (sum * 1000.0) as i64
}

fn sorting(size: usize) -> i64 {
    let mut nums = Vec::new();
    let mut x: i64 = 12345;
    for _ in 0..size {
        x = (x * 1103515245 + 12345) % 2147483648;
        nums.push(x);
    }
    nums.sort();
    nums[size / 2]
}

fn matrix(n: usize) -> i64 {
    let (mut a, mut b) = (Vec::new(), Vec::new());
    for i in 0..n * n {
        a.push((i % 7) as f64);
        b.push((i % 5) as f64);
    }
    let mut total = 0.0;
    for i in 0..n {
        for j in 0..n {
            let mut sum = 0.0;
            for k in 0..n {
                sum += a[i * n + k] * b[k * n + j];
            }
            total += sum;
        }
    }
    total as i64
}

fn timed(name: &str, work: impl FnOnce() -> i64) {
    let start = Instant::now();
    let result = work();
    println!("{name}: {} ms ({result})", start.elapsed().as_millis());
}

fn main() {
    timed("calls", || fib(black_box(38)));
    timed("sieve", || sieve(black_box(20_000_000)));
    timed("lists", || lists(black_box(10_000_000)));
    timed("words", || words(black_box(3_000_000)));
    timed("structs", || structs(black_box(100_000_000)));
    timed("floats", || floats(black_box(100_000_000)));
    timed("sorting", || sorting(black_box(3_000_000)));
    timed("matrix", || matrix(black_box(500)));
}
