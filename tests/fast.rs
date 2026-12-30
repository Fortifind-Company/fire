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
