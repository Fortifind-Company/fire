//! Small structs are kept in registers and lists of numbers without tags. Both must work like
//! everything else.

mod common;

use common::*;

fn passes(file: &str, tests: &str) {
    let o = fire(&["test", file], "");
    let text = String::from_utf8_lossy(&o.stdout) + String::from_utf8_lossy(&o.stderr);
    assert!(o.status.success() && text.contains(&format!("{tests} passed, 0 failed")), "{text}");
}

#[test]
fn lists() {
    passes("tests/lists.fire", "4");
}

#[test]
fn loops() {
    passes("tests/loops.fire", "24");
    // The steps of a list share one loop, but the first error is the one that comes first when each
    // step is done for the whole list.
    let steps = "xs.map(x => 10 / x).filter(x => 9223372036854775807 + x > 0)";
    for body in [format!("print({steps})"), format!("print({steps}.len())"), format!("print({steps}.fold(0, (s, x) => s + x))")] {
        stops(&format!("let xs = [5, 0]\n{body}"), "division by zero");
        stops(&format!("let xs = [5, 2]\n{body}"), "this result is too large for `int`");
    }
    let half = "fn half(x: int) -> int { 100 / (x - 3) }\nfn main() { print([1, 2, 3].map(half).map(x => x + 1).fold(0, (s, x) => s + x)) }";
    let (ok, _, err) = on("run", half);
    assert!(!ok && err.contains("in `half`, called at"), "{err}");
    // An index is still checked when the list was looked up before the loop.
    stops("let mut xs = [1, 2]\nfor i in 0..3 { xs[i] = 7 }", "index 2 is out of range: the list has 2 items");
    stops("let xs = [1.5]\nlet mut s = 0.0\nfor i in 0..3 { s += xs[i] }\nprint(s)", "index 1 is out of range: the list has 1 item");
}

#[test]
fn lists_of_structs() {
    passes("tests/rows.fire", "8");
    let p = "struct P { x: int, y: float }\n";
    let both = |body: &str, error: &str| {
        let (ok, _, err) = on("run", &format!("{p}fn main() {{\nlet mut ps = [P {{ x: 1, y: 0.5 }}]\nlet mut n = 0\n{body}\n}}"));
        assert!(!ok && err.contains(error), "{body}: {err}");
    };
    let outside = "index 1 is out of range: the list has 1 item";
    both("for i in 0..2 { ps[i].x = 2 }", outside);
    both("for i in 0..2 { n += ps[i].x }", outside);
    both("for i in 0..2 { ps[i] = ps[0] }", outside);
    both("while n < 3 { n += 1\nps[0].x *= 4000000000000 }", "this result is too large for `int`");
    both("ps[0].x /= n", "division by zero");
    let any = "struct Pair<T> { a: T, b: T }\nfn change<T>(ps: [Pair<T>], i: int) -> [Pair<T>] {\nlet mut all = ps\nall[i].a = all[0].b\nall\n}\n";
    let (ok, _, err) = on("run", &format!("{any}fn main() {{ print(change([Pair {{ a: 1, b: 2 }}], 1)) }}"));
    assert!(!ok && err.contains(outside), "{err}");
}

#[test]
fn ranges() {
    passes("tests/ranges.fire", "4");
    // No list is made, but the error is the one that a list would lead to: each step is done for
    // everything before the next one.
    for (steps, error) in [
        ("range(0, 6).map(x => 7 / (x - 5)).map(x => 7 / x)", "division by zero"),
        ("range(0, 6).map(x => [1, 2, 3][x])", "index 3"),
        ("range(0, 6).map(x => [1, 2, 3][x]).map(x => 1 / (x - 1))", "index 3"),
        ("range(0, 6).fold(1, (t, x) => t * 4000000000)", "this result is too large for `int`"),
        ("range(0, 6 / range(0, 0).len())", "division by zero"),
        ("range(0, 4).map(x => range(0, x).map(y => 10 / (y - 2)).len())", "division by zero"),
    ] {
        let (ok, _, err) = on("run", &format!("fn main() {{ print({steps}) }}"));
        assert!(!ok && err.contains(error), "{steps}: {err}");
    }
}

#[test]
fn maps() {
    passes("tests/maps.fire", "6");
    let stops = |body: &str, error: &str| {
        let (ok, _, err) = on("run", &format!("fn main() {{\nlet mut m = [1: 2]\nlet mut b = [1: true]\nlet mut n = 7\n{body}\nprint(m)\nprint(b)\nprint(n)\n}}"));
        assert!(!ok && err.contains(error), "{body}: {err}");
    };
    let none = "the map has no key 7";
    for body in ["n = m[n]", "m[n] += 1", "b[1] = b[n]", "for i in 1..9 { n += m[i * n] }", "print([1: \"a\"][n])", "print([1: [1: 2]][1][n])"] {
        stops(body, none);
    }
    stops("m[1] *= 9223372036854775807", "this result is too large for `int`");
    stops("print(m[-9223372036854775807 - 1])", "the map has no key -9223372036854775808");
    let any = "fn add<K, V: Num>(m: [K: V], k: K, v: V) -> [K: V] {\nlet mut all = m\nall[k] += v\nall\n}\n";
    let (ok, _, err) = on("run", &format!("{any}fn main() {{ print(add([1: 2], 7, 1)) }}"));
    assert!(!ok && err.contains(none), "{err}");
}

#[test]
fn recursion() {
    let down = "fn down(n: int) -> int { if n == 0 { 0 } else { 1 + down(n - 1) } }\nfn main() { print(down(DEEP)) }";
    program(&down.replace("DEEP", "9900"), "9900");
    let (ok, _, err) = on("run", &down.replace("DEEP", "20000"));
    assert!(!ok && err.contains("too much recursion: more than 10000 calls are active") && err.contains("in `down`, called at"), "{err}");
    // An error deep inside says how it got there, as with real calls.
    let (ok, _, err) = on("run", "fn f(n: int) -> int { if n == 0 { 1 / n } else { f(n - 1) + f(n - 1) } }\nfn main() { print(f(5)) }");
    assert!(!ok && err.starts_with("error: division by zero") && err.matches("in `f`, called at").count() == 6, "{err}");
    // 10000 calls with `main`, also of functions that call each other or end with a call.
    for code in [
        "fn f(n: int) -> int { if n == 0 { 0 } else { 1 + f(n - 1) } }",
        "fn f(n: int) -> bool { if n == 0 { true } else { f(n - 1) } }",
        "fn f(n: int) -> int { if n == 0 { 0 } else { f(n - 1) + f(0) } }",
        "fn f(n: int) -> int { if n == 0 { 0 } else { g(n - 1) + 1 } }\nfn g(n: int) -> int { if n == 0 { 0 } else { f(n - 1) + 1 } }",
    ] {
        let run = |n: i32| on("run", &format!("{code}\nfn main() {{ let x = f({n}) }}"));
        assert!(run(9998).0, "{code}");
        let (ok, _, err) = run(9999);
        assert!(!ok && err.starts_with("error: too much recursion: more than 10000 calls are active"), "{code}\n{err}");
    }
    // Each step fails only near the end, and the error is the first one.
    for (code, want) in [
        ("fn f(n: int, k: int) -> int { if k == 0 { n } else { f(n * 3, k - 1) } }\nfn main() { print(f(1, 39)); print(f(1, 60)) }", "too large for `int`"),
        ("fn f(n: int, k: int) -> int { if k == 0 { n } else { f(n, k - 1) + f(n, k - 1) } }\nfn main() { print(f(9223372036854775807, 0)); print(f(9223372036854775807, 9)) }", "too large for `int`"),
        ("fn f(n: int, k: int) -> int { if k == 0 { 100 / n } else { f(n - 1, k - 1) % 9 } }\nfn main() { print(f(9, 7)); print(f(9, 9)) }", "division by zero"),
    ] {
        let (ok, out, err) = on("run", code);
        assert!(!ok && out.lines().count() == 1 && err.contains(want) && err.contains("in `f`, called at"), "{code}\n{out}{err}");
    }
}

/// Checks that can never fail are left out, but not the others.
#[test]
fn checks_at_the_edges() {
    stops("let xs = [1, 2, 3]\nfor i in 0..xs.len() { print(xs[i + 1]) }", "index 3 is out of range: the list has 3 items");
    stops("let xs = [1, 2, 3]\nfor i in 0..xs.len() { print(xs[i - 1]) }", "index -1 is out of range");
    stops("let xs = [1, 2, 3]\nfor i in 0..xs.len() + 1 { print(xs[i]) }", "index 3 is out of range");
    stops("let mut xs = [1, 2, 3]\nfor i in 0..xs.len() { print(xs[i])\nxs.pop() }", "index 2 is out of range: the list has 1 item");
    stops("let mut xs = [1, 2, 3]\nlet mut i = 0\nwhile i < xs.len() { xs = [7]\nprint(xs[i])\ni += 1\nprint(xs[i]) }", "index 1 is out of range");
    stops("let xs = [1, 2, 3]\nlet ys = [1]\nfor i in 0..xs.len() { print(ys[i]) }", "index 1 is out of range: the list has 1 item");
    stops("let most = 9223372036854775807\nfor i in most - 1..most { print(i + 1)\nprint(i + 2) }", "too large for `int`");
    stops("let mut n = -9223372036854775807\nwhile n < 0 { n = n - 1 }", "too large for `int`");
    stops("for i in 0..5 { print(10 / (3 - i)) }", "division by zero");
    stops("print([1, 2, 3, 4, 5, 6, 9223372036854775807, 8].fold(0, (s, x) => s + x))", "too large for `int`");
    stops("print([1, 2, 3, 4, 5, 6, 7].map(x => 10 / (x - 6)))", "division by zero");
    stops("print([1].repeat(-1))", "can't repeat this list -1 times");
    stops("print([1, 2].repeat(9223372036854775807))", "can't repeat this list 9223372036854775807 times");
    // How far a step goes can change in the loop.
    let steps = "let xs = [1, 2, 3, 4, 5, 6, 7, 8, 9]\nlet mut i = 0\nlet mut by = 1\nfor n in 0..6 { if i < xs.len() { print(xs[i]) }\nSTEP\nby = -3 }";
    for step in ["i += by * 2", "i += by", "i -= -by", "i += by + 1"] {
        stops(&steps.replace("STEP", step), "index -");
    }
    // Code that can never run is compiled too.
    prints("let n = 5\nfor i in 0..n { if i > 3 && i < 2 { print(7 / (i % 1)) } }\nprint(\"fine\")", "fine");
}

/// Loops are tested once before they start. When something in the middle would fail, everything until
/// there still happens, and the error is the exact one.
#[test]
fn errors_in_the_middle_of_loops() {
    for (code, out, want) in [
        ("let xs = [1, 2, 3, 4, 5]\nfor i in 0..9 { print(xs[i]) }", "1 2 3 4 5", "index 5 is out of range: the list has 5 items"),
        ("let xs = [1, 2, 3, 4, 5]\nfor i in 0..5 { print(xs[4 - i * 2]) }", "5 3 1", "index -2 is out of range"),
        ("let most = 9223372036854775807\nlet xs = [0].repeat(9)\nfor i in 0..9 { print(xs[i] + (most / 6) * i) }", "0 1537228672809129301 3074457345618258602 4611686018427387903 6148914691236517204 7686143364045646505 9223372036854775806", "too large for `int`"),
        ("let xs = [0].repeat(9)\nfor i in 0..9 { print(xs[i * 4611686018427387904]) }", "0", "index 4611686018427387904 is out of range"),
        ("let rows = [[1, 2, 3, 4, 5], [6, 7]]\nlet mut y = 1\nfor x in 0..5 { print(rows[y][x]) }", "6 7", "index 2 is out of range: the list has 2 items"),
        ("let mut rows = [[1, 2, 3, 4, 5], [6, 7]]\nfor x in 0..5 { rows[1][x] = 0\nprint(x) }", "0 1", "index 2 is out of range: the list has 2 items"),
        ("let mut rows = [[1, 2, 3, 4]]\nlet y = 1\nfor x in 0..4 { print(x)\nrows[y][x] = 0 }", "0", "index 1 is out of range: the list has 1 item"),
        ("let mut xs = [4, 3, 2, 1, 0]\nfor i in 0..5 { if i == 2 { xs = [7, 8] }\nprint(xs[i]) }", "4 3", "index 2 is out of range: the list has 2 items"),
        // The items are inside the first list, but not the numbers in them inside the second.
        ("let at = [1, 0, -5, 1, 0]\nlet mut xs = [0].repeat(5)\nfor i in 0..5 { print(i)\nxs[at[i]] = 1 }", "0 1 2", "index -5 is out of range: the list has 5 items"),
        ("let at = [1, 0, 5, 1, 0]\nlet mut xs = [true].repeat(5)\nfor i in 0..5 { print(i)\nxs[at[i]] = false }", "0 1 2", "index 5 is out of range: the list has 5 items"),
        ("let at = [[1, 0, 5, 1, 0]]\nlet mut xs = [[0].repeat(5)]\nfor i in 0..5 { print(i)\nxs[0][at[0][i]] = 1 }", "0 1 2", "index 5 is out of range: the list has 5 items"),
    ] {
        let (ok, got, err) = on("run", &format!("fn main() {{\n{code}\n}}"));
        assert!(!ok && got.split_whitespace().eq(out.split(' ')) && err.contains(want), "{code}\n{got}{err}");
    }
}

/// Short choices are made without a jump, but only when nothing in them can fail.
#[test]
fn choices_that_could_fail() {
    let next = "let next = if n % 2 == 0 { n / 2 } else { 3 * n + 1 }\nprint(next)";
    prints(&format!("for n in [3074457345618258601, 6148914691236517206] {{ {next} }}"), "9223372036854775804\n3074457345618258603");
    stops(&format!("for n in [3074457345618258603] {{ {next} }}"), "too large for `int`");
    stops("let mut x = 9223372036854775807\nfor i in 0..3 { if i < 5 { x += i } }", "too large for `int`");
    prints("let mut x = 9223372036854775807\nfor i in 0..3 { if i > 5 { x += i } }\nprint(x)", "9223372036854775807");
    prints("let xs = [1, 2]\nlet i = 7\nlet n = 0\nprint(if i < 2 { xs[i] } else { 5 })\nprint(if n == 0 { 4 } else { 9 / n })", "5\n4");
}

#[test]
fn small_structs() {
    passes("tests/flat.fire", "5");
    // An error inside one of these functions says where it was.
    let o = fire(&["run", "tests/flat.fire"], "");
    let err = String::from_utf8_lossy(&o.stderr);
    assert_eq!(String::from_utf8_lossy(&o.stdout).trim_end(), "P { x: 2.0, v: 1.0 }");
    assert!(err.starts_with("error: division by zero") && err.contains("in `fails`, called at"), "{err}");
}

#[test]
fn texts_with_values() {
    let long = "0123456789".repeat(20);
    prints("print(\"${1}${-20}${300}\")\nprint(\"a${1.5}b${true}c${none}\")\nprint(\"<${\"\"}>\")", "1-20300\na1.5btruecnone\n<>");
    prints(&format!("let s = \"{long}\"\nprint(\"<${{s}}${{7}}>\")\nprint(\"${{s}}${{s}}\".len())"), &format!("<{long}7>\n400"));
    let many: String = (0..70).map(|i| format!("x${{{i}}}")).collect();
    let want: String = (0..70).map(|i| format!("x{i}")).collect();
    prints(&format!("for i in 0..2 {{ print(\"{many}\") }}"), &format!("{want}\n{want}"));
    // An error in the middle of a text must not harm the parts that are in the code.
    let (ok, out, _) = on(
        "test",
        "fn label(n: int) -> str { \"ab${n}cd${10 / n}ef\" }\ntest \"stops\" (n: int) { assert label(n % 3) != \"\" }\ntest \"works\" { for i in 0..3 { assert label(2) == \"ab2cd5ef\" } }",
    );
    assert!(!ok && out.contains("1 passed, 1 failed"), "{out}");
}
