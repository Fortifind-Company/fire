// The same 16 kinds of work as in `rust.fire`, for a comparison. For each: its name, the result and milliseconds.
// `rustc --edition 2024 -O bench/rust.rs`
use std::{collections::HashMap, hint::black_box, time::Instant};
#[derive(Clone, Copy)]
struct P {
    x: f64,
    y: f64,
    z: f64,
    vx: f64,
    vy: f64,
    vz: f64,
    m: f64,
}
#[allow(dead_code)]
struct Item {
    id: i64,
    group: i64,
    price: f64,
}
enum Tree {
    Leaf,
    Node(Box<Tree>, Box<Tree>),
}
enum Op {
    Add(i64),
    Mul(i64),
    Jump(i64, i64),
    Stop,
}
fn int_map(n: i64) -> i64 {
    let mut seen: HashMap<i64, i64> = HashMap::new();
    for i in 0..n {
        *seen.entry(i * 7919 % 100003).or_insert(0) += i
    }
    seen.len() as i64 + seen[&7] % 1000
}
fn numbers(n: i64) -> Vec<i64> {
    let mut out = Vec::new();
    let mut x = 12345i64;
    for _ in 0..n {
        x = (x * 1103515245 + 12345) % 2147483648;
        out.push(x)
    }
    out
}
fn sorting(n: i64) -> i64 {
    let mut s = numbers(n);
    s.sort();
    s[n as usize / 2]
}
fn by_hand(n: usize) -> i64 {
    let mut a = numbers(n as i64);
    for i in 1..n {
        let v = a[i];
        let mut j = i;
        while j > 0 && a[j - 1] > v {
            a[j] = a[j - 1];
            j -= 1
        }
        a[j] = v
    }
    a[n / 2]
}
fn matrix(n: usize) -> i64 {
    let (mut a, mut b) = (vec![], vec![]);
    for i in 0..n * n {
        a.push((i % 7) as f64);
        b.push((i % 5) as f64)
    }
    let mut c = vec![0.0; n * n];
    for i in 0..n {
        for j in 0..n {
            let mut s = 0.0;
            for k in 0..n {
                s += a[i * n + k] * b[k * n + j]
            }
            c[i * n + j] = s
        }
    }
    c.iter().sum::<f64>() as i64
}
fn rows(n: usize) -> i64 {
    let a: Vec<Vec<i64>> = (0..n)
        .map(|i| (0..n).map(|j| (i * j % 10) as i64).collect())
        .collect();
    let mut t = 0;
    for r in 0..20 {
        for i in 0..n {
            for j in 0..n {
                t += a[i][j] * (j as i64 + r)
            }
        }
    }
    t
}
fn planets(steps: i64) -> i64 {
    let mut ps = vec![];
    for i in 0..5 {
        let f = i as f64;
        ps.push(P {
            x: f * 1.5,
            y: 3.0 - f,
            z: f * 0.5,
            vx: 0.1 * f,
            vy: 0.2,
            vz: 0.05 * f,
            m: 1.0 + f,
        })
    }
    for _ in 0..steps {
        for i in 0..5 {
            let p = ps[i];
            let (mut ax, mut ay, mut az) = (0.0, 0.0, 0.0);
            for j in 0..5 {
                if j != i {
                    let q = ps[j];
                    let (dx, dy, dz) = (q.x - p.x, q.y - p.y, q.z - p.z);
                    let d = dx * dx + dy * dy + dz * dz + 0.01;
                    let f = q.m / (d * d.sqrt());
                    ax += dx * f;
                    ay += dy * f;
                    az += dz * f
                }
            }
            ps[i].vx += ax * 0.001;
            ps[i].vy += ay * 0.001;
            ps[i].vz += az * 0.001
        }
        for i in 0..5 {
            let p = ps[i];
            ps[i].x = p.x + p.vx * 0.001;
            ps[i].y = p.y + p.vy * 0.001;
            ps[i].z = p.z + p.vz * 0.001
        }
    }
    ps.iter().fold(0.0, |t, p| t + p.x * 1000.0) as i64
}
fn build(n: i64) -> String {
    let mut s = String::new();
    for i in 0..n {
        s += "x";
        if i % 10 == 0 {
            s += &i.to_string()
        }
    }
    s
}
fn text(n: i64) -> i64 {
    build(n).chars().count() as i64
}
fn parsing(n: i64) -> i64 {
    let lines = (0..n)
        .map(|i| format!("{i},name{},{}", i % 100, i * 3))
        .collect::<Vec<_>>()
        .join("\n");
    let mut t = 0;
    for line in lines.lines() {
        let f: Vec<&str> = line.split(',').collect();
        t += f[0].parse::<i64>().unwrap_or(0)
            + f[2].parse::<i64>().unwrap_or(0)
            + f[1].chars().count() as i64
    }
    t
}
fn grow(d: i64) -> Tree {
    if d == 0 {
        Tree::Leaf
    } else {
        Tree::Node(Box::new(grow(d - 1)), Box::new(grow(d - 1)))
    }
}
fn count(t: &Tree) -> i64 {
    match t {
        Tree::Leaf => 1,
        Tree::Node(a, b) => 1 + count(a) + count(b),
    }
}
fn trees(d: i64) -> i64 {
    let mut t = 0;
    for _ in 0..10 {
        t += count(&grow(d))
    }
    t
}
fn distance(n: usize) -> i64 {
    let a: Vec<i64> = (0..n as i64).map(|i| i * 7 % 26).collect();
    let b: Vec<i64> = (0..n as i64).map(|i| i * 11 % 26).collect();
    let mut old: Vec<i64> = (0..=n as i64).collect();
    for i in 0..n {
        let mut now = vec![i as i64 + 1; n + 1];
        for j in 0..n {
            let mut best = old[j] + if a[i] == b[j] { 0 } else { 1 };
            if old[j + 1] + 1 < best {
                best = old[j + 1] + 1
            }
            if now[j] + 1 < best {
                best = now[j] + 1
            }
            now[j + 1] = best
        }
        old = now
    }
    old[n]
}
fn collatz(n: i64) -> i64 {
    let mut most = 0;
    for i in 1..n {
        let mut x = i;
        let mut c = 0;
        while x != 1 {
            x = if x % 2 == 0 { x / 2 } else { 3 * x + 1 };
            c += 1
        }
        if c > most {
            most = c
        }
    }
    most
}
fn fractal(n: i64) -> i64 {
    let mut t = 0;
    for py in 0..n {
        for px in 0..n {
            let cx = px as f64 / n as f64 * 3.0 - 2.0;
            let cy = py as f64 / n as f64 * 2.0 - 1.0;
            let (mut x, mut y, mut i) = (0.0, 0.0, 0);
            while i < 100 && x * x + y * y < 4.0 {
                let old = x;
                x = x * x - y * y + cx;
                y = 2.0 * old * y + cy;
                i += 1
            }
            t += i
        }
    }
    t
}
fn shop(n: i64) -> i64 {
    let items: Vec<Item> = (0..n)
        .map(|i| Item {
            id: i,
            group: i % 10,
            price: (i % 100) as f64,
        })
        .collect();
    let mut sums = vec![0.0; 10];
    for _ in 0..5 {
        for item in &items {
            if item.price > 10.0 {
                sums[item.group as usize] += item.price
            }
        }
    }
    sums.iter().sum::<f64>() as i64
}
fn machine(n: i64) -> i64 {
    let ops = black_box(vec![
        Op::Add(3),
        Op::Mul(5),
        Op::Add(-7),
        Op::Jump(0, 1),
        Op::Stop,
    ]);
    let (mut at, mut x, mut left) = (0i64, 1i64, n);
    loop {
        match &ops[at as usize] {
            Op::Add(k) => {
                x += k;
                at += 1
            }
            Op::Mul(k) => {
                x = x * k % 1000003;
                at += 1
            }
            Op::Jump(to, by) => {
                left -= by;
                at = if left > 0 { *to } else { at + 1 }
            }
            Op::Stop => return x,
        }
    }
}
fn hash(n: i64) -> i64 {
    let data: Vec<i64> = (0..1000000).map(|i| i * 31 % 256).collect();
    let mut h = 1469598103934665603i64;
    for _ in 0..n {
        for b in &data {
            h = (h ^ b).wrapping_mul(1099511628211)
        }
    }
    h % 1000
}
fn ack(m: i64, n: i64) -> i64 {
    if m == 0 {
        n + 1
    } else if n == 0 {
        ack(m - 1, 1)
    } else {
        ack(m - 1, ack(m, n - 1))
    }
}
fn time(name: &str, work: impl Fn() -> i64) {
    let a = Instant::now();
    let r = work();
    println!("{name} {r} {}", a.elapsed().as_millis())
}
fn main() {
    std::thread::Builder::new()
        .stack_size(1 << 28)
        .spawn(|| {
            time("intmap", || int_map(black_box(10000000)));
            time("sort", || sorting(black_box(2000000)));
            time("insertion", || by_hand(black_box(20000)));
            time("matrix", || matrix(black_box(400)));
            time("rows", || rows(black_box(1500)));
            time("planets", || planets(black_box(500000)));
            time("text", || text(black_box(10000000)));
            time("parsing", || parsing(black_box(500000)));
            time("trees", || trees(black_box(18)));
            time("distance", || distance(black_box(5000)));
            time("collatz", || collatz(black_box(500000)));
            time("fractal", || fractal(black_box(700)));
            time("shop", || shop(black_box(3000000)));
            time("machine", || machine(black_box(20000000)));
            time("hash", || hash(black_box(100)));
            time("ack", || ack(black_box(3), black_box(9)));
        })
        .unwrap()
        .join()
        .unwrap();
}
