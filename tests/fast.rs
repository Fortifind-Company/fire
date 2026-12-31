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
    passes("tests/loops.fire", "10");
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
fn recursion() {
    let down = "fn down(n: int) -> int { if n == 0 { 0 } else { 1 + down(n - 1) } }\nfn main() { print(down(DEEP)) }";
    program(&down.replace("DEEP", "9900"), "9900");
    let (ok, _, err) = on("run", &down.replace("DEEP", "20000"));
    assert!(!ok && err.contains("too much recursion: more than 10000 calls are active") && err.contains("in `down`, called at"), "{err}");
    // An error deep inside says how it got there, as with real calls.
    let (ok, _, err) = on("run", "fn f(n: int) -> int { if n == 0 { 1 / n } else { f(n - 1) + f(n - 1) } }\nfn main() { print(f(5)) }");
    assert!(!ok && err.starts_with("error: division by zero") && err.matches("in `f`, called at").count() == 6, "{err}");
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
