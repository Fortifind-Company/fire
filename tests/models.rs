//! What AI models meet that learned other languages: the guide, and the hints for old habits.
mod common;
use common::{fire, on, program, rejects};

fn guide(topic: &str) -> (bool, String) {
    let o = fire(&["guide", topic], "");
    (o.status.success(), String::from_utf8(o.stdout).unwrap().replace("\r\n", "\n"))
}

/// Code that doesn't work, a part of the hint, and code in `main` that does what the hint says and prints `ok`.
const HABITS: &[(&str, &str, &str)] = &[
    ("print(f\"n {1}\")", "`\"n is ${n}\"`", "let n = 1\nif \"n is ${n}\" == \"n is 1\" { print(\"ok\") }"),
    ("for i in range(3) { }", "for i in 0..n", "for i in 0..1 { print(\"ok\") }"),
    ("let xs = [1, 2, 3]\nprint(xs[0:2])", "xs.slice(0, 2)", "let xs = [1, 2, 3]\nif xs.slice(0, 2) == [1, 2] { print(\"ok\") }"),
    ("let ys = [x * 2 for x in [1]]", "xs.map(x => x * 2)", "let xs = [1]\nif xs.map(x => x * 2) == [2] { print(\"ok\") }"),
    ("print(7 // 2)\nprint(1)", "`7 / 2` is already `3`", "if 7 / 2 == 3 { print(\"ok\") }"),
    ("print(\", \".join([\"a\"]))", "`list.join(\", \")`", "print([\"o\", \"k\"].join(\"\"))"),
    ("let f = lambda x: x + 1", "x => x + 1", "let f = (x: int) => x + 1\nif f(1) == 2 { print(\"ok\") }"),
    ("print(int(\"3\"))", "parse_int(text)", "if parse_int(\"3\") == some(3) { print(\"ok\") }"),
    ("print(sorted([2, 1]))", "list.sort()", "if [2, 1].sort() == [1, 2] { print(\"ok\") }"),
    ("print(sum([1, 2]))", "list.fold(0, (total, x) => total + x)", "if [1, 2].fold(0, (total, x) => total + x) == 3 { print(\"ok\") }"),
    ("for i, x in enumerate([1]) { }", "for i, x in list", "for i, x in [1] { print(\"ok\") }"),
    ("print(sqrt(4.0))", "it is a method: `x.sqrt(...)`", "if 4.0.sqrt() == 2.0 { print(\"ok\") }"),
    ("let m = [\"a\": 1]\nfor k, v in m.items() { }", "for key, value in map", "let m = [\"ok\": 1]\nfor key, value in m { print(key) }"),
    ("let f: Result<int, str> = .Ok(1)\nprint(f ?? 2)", "`match x { .Ok(v) => v, .Err(why) => other }`", "let f: Result<int, str> = .Err(\"no\")\nif match f { .Ok(v) => v, .Err(why) => 2 } == 2 { print(\"ok\") }"),
    ("if true { pass }", "an empty block is `{ }`", "if true { }\nprint(\"ok\")"),
    ("let a: int? = none\nif a is none { }", "x.is_none()", "let a: int? = none\nif a.is_none() && a == none { print(\"ok\") }"),
    ("if 1 = 1 { }", "write `==`", "if 1 == 1 { print(\"ok\") }"),
    ("if 1 === 1 { }", "write `==`", "if 1 == 1 { print(\"ok\") }"),
    ("if 1 !== 2 { }", "write `!=`", "if 1 != 2 { print(\"ok\") }"),
    ("print(`a`)", "text uses double quotes", "print(\"ok\")"),
    ("print([1].length)", "write `x.len()`", "if [1].len() == 1 { print(\"ok\") }"),
    ("[1].forEach(x => print(x))", "for x in list", "for x in [\"ok\"] { print(x) }"),
    ("print([1].includes(1))", "x.contains(y)", "if [1].contains(1) { print(\"ok\") }"),
    ("print(\"a\".toUpperCase())", "text.upper()", "if \"a\".upper() == \"A\" { print(\"ok\") }"),
    ("print([[1], [2]].flatten())", "list.fold([], (all, x) => all + x)", "if [[1], [2]].fold([], (all, x) => all + x) == [1, 2] { print(\"ok\") }"),
    ("print(\"ab\".reversed())", "text.chars().reverse().join(\"\")", "let text = \"ko\"\nprint(text.chars().reverse().join(\"\"))"),
    ("print(\"7\".padStart(3))", "\" \".repeat(width - text.len()) + text", "let text = \"7\"\nif \" \".repeat(3 - text.len()) + text == \"  7\" { print(\"ok\") }"),
    ("print(2.345.toFixed(2))", "(x * 100.0).round() / 100.0", "let x = 2.346\nif (x * 100.0).round() / 100.0 == 2.35 { print(\"ok\") }"),
    ("for (let i = 0; i < 3; i++) { }", "for i in 0..10", "for i in 0..1 { print(\"ok\") }"),
    ("switch 1 { }", "match x { 1 => ...", "match 1 {\n1 => print(\"ok\")\n_ => {}\n}"),
    ("print(JSON.stringify(1))", "to_json(x)", "let user: Result<int, str> = from_json(\"1\")\nif to_json(1) == \"1\" && user == .Ok(1) { print(\"ok\") }"),
    ("print(Math.floor(1.5))", "x.floor()", "if 1.5.floor() == 1.0 { print(\"ok\") }"),
    ("println!(\"hi {}\", 1)", "there are no macros", "let a = \"ok\"\nprint(\"${a}\")"),
    ("let v = vec![1]", "let mut xs: [int] = []", "let mut xs: [int] = []\nif xs.len() == 0 { print(\"ok\") }"),
    ("let mut m = HashMap::new()", "an empty one `[:]`", "let mut m: [str: int] = [:]\nif m.len() == 0 { print(\"ok\") }"),
    ("x := 1", "let x = 1", "let x = 1\nif x == 1 { print(\"ok\") }"),
    ("x: int = 1", "let x: int = 1", "let x: int = 1\nif x == 1 { print(\"ok\") }"),
    ("int x = 1;", "let x = 1", "let x = 1;\nif x == 1 { print(\"ok\") }"),
    ("match 5 {\n0..=9 => print(1)\n_ => {}\n}", "if x >= 0 && x <= 9", "let x = 5\nif x >= 0 && x <= 9 { print(\"ok\") }"),
    ("let (a, b) = (1, 2)", "there are no tuples", "print(\"ok\")"),
    ("print(\"a\" * 3)", "text.repeat(3)", "if \"a\".repeat(3) == \"aaa\" { print(\"ok\") }"),
    ("print(\"n %d\" % 1)", "`\"n is ${n}\"`", "print(\"ok\")"),
    ("print(\"a\", 1)", "it prints one value", "let a = \"o\"\nlet b = \"k\"\nprint(\"${a}${b}\")"),
    ("let n = 1\nif n { }", "write `x != 0`", "let x = 1\nif x != 0 { print(\"ok\") }"),
    ("let xs = [1]\nif xs { }", "x.len() > 0", "let x = [1]\nif x.len() > 0 { print(\"ok\") }"),
    ("let a: int? = some(1)\nprint(a + 1)", "?? default", "let a: int? = some(1)\nif (a ?? 0) + 1 == 2 { print(\"ok\") }"),
    ("if 1 > 0:\n    print(1)", "without `:`", "if 1 > 0 { print(\"ok\") }"),
    ("let mut xs = [:]\nxs.push(1)", "an empty list is `let mut xs: [int] = []`", "let mut xs: [int] = []\nxs.push(1)\nif xs == [1] { print(\"ok\") }"),
    ("let m = [\"b\": 1, \"a\": 2]\nfor k, v in m.sort_by(x => x.0) { }", "there are no tuples", "let m = [\"k\": 1, \"o\": 2]\nfor key, value in m { if value == 2 { print(key + \"k\") } }"),
    ("let m = [\"b\": 1]\nprint(m.sort())", "map.keys().sort_by(key => map[key])", "let map = [\"k\": 2, \"o\": 1]\nprint(map.keys().sort_by(key => map[key]).join(\"\"))"),
    ("let m = [\"b\": 1]\nprint(m.map(x => x))", "map.values()", "let map = [\"b\": 1]\nfor key, value in map { if map.values() == [value] && map.keys() == [key] { print(\"ok\") } }"),
    ("let xs = [0; 5]", "[0].repeat(5)", "if [0].repeat(5) == [0, 0, 0, 0, 0] { print(\"ok\") }"),
    ("let xs = [0] * 3", "[0].repeat(3)", "if [0].repeat(3) == [0, 0, 0] { print(\"ok\") }"),
    ("let xs: [int; 2] = [1, 2]", "write `[int]`", "let xs: [int] = [1, 2]\nif xs.len() == 2 { print(\"ok\") }"),
    ("let xs: [int] = [:]", "an empty list is `[]`", "let xs: [int] = []\nif xs.len() == 0 { print(\"ok\") }"),
    ("let m: [str: int] = []", "an empty map is `[:]`", "let m: [str: int] = [:]\nif m.len() == 0 { print(\"ok\") }"),
    ("let n = 3\nprint(n.to_int())", "already `int`; leave `.to_int()` out", "let n = 3\nif n == 3 { print(\"ok\") }"),
    ("print(total)", "exists only in the function or test that makes it", "let total = 1\nif total == 1 { print(\"ok\") }"),
    ("let a: int? = .none", "write `none` without the point", "let x: int? = none\nif x == none { print(\"ok\") }"),
    ("let a: int? = .some(1)", "`some(x)` for a value", "let a: int? = some(1)\nif a != none { print(\"ok\") }"),
    ("let a: int? = .None", "write `none` without the point", "print(\"ok\")"),
    ("let a: int? = none\nif a.none { }", "`x == none` asks", "let x: int? = none\nif x == none { print(\"ok\") }"),
    ("let a: int? = none\nmatch a { .Some(x) => {}, .None => {} }", "`some(x)` and `none`, without a point", "let a: int? = none\nmatch a { some(x) => {}, none => print(\"ok\") }"),
    ("print([\"a\"].max_by(x => x.len()))", "`list.sort_by(x => -x.len())[0]` for the item with the largest", "let list = [\"z\", \"ok\", \"y\"]\nprint(list.sort_by(x => -x.len())[0])"),
    ("print([\"a\"].max(x => x.len()))", "`list.sort_by(x => -x.len())[0]`", "let list = [\"abc\", \"ok\"]\nprint(list.sort_by(x => x.len())[0])"),
    ("print([\"a\"].sort(x => x.len()))", "write `list.sort_by(x => x.len())`", "let list = [\"bcd\", \"a\"]\nif list.sort_by(x => x.len()) == [\"a\", \"bcd\"] { print(\"ok\") }"),
    ("let m = [\"a\": 1]\nprint(m.max_by(x => x))", "`map.keys().sort_by(key => -map[key])[0]`", "let map = [\"a\": 1, \"ok\": 5, \"z\": 3]\nprint(map.keys().sort_by(key => -map[key])[0])"),
    ("let m = [\"a\": 2]\nif m.get(\"a\") ?? \"\" == 2 { }", "expected", "let m = [\"a\": 2]\nif m.get(\"a\") ?? 0 == 2 && m.get(\"b\") ?? 1 + 1 > 1 { print(\"ok\") }"),
];

#[test]
fn hints_for_habits() {
    let mut good = String::new();
    for (i, (bad, hint, fixed)) in HABITS.iter().enumerate() {
        rejects(&format!("fn main() {{\n{bad}\n}}"), hint);
        good.push_str(&format!("fn f{i}() {{\n{fixed}\n}}\n"));
    }
    let calls: Vec<String> = (0..HABITS.len()).map(|i| format!("print({i})\nf{i}()")).collect();
    let want: Vec<String> = (0..HABITS.len()).map(|i| format!("{i}\nok")).collect();
    program(&format!("{good}fn main() {{\n{}\n}}", calls.join("\n")), &want.join("\n"));

    for (bad, hint) in [
        ("struct A { name: str, age: int }\nfn f(xs: [A]) { print(xs.sort()) }", "`list.sort_by(x => x.age)`; `x => -x.age` puts the largest first"),
        ("struct A { name: str }\nfn f(xs: [A]) { print(xs.sort()) }", "`list.sort_by(x => x.name)`"),
        ("fn f(xs: &mut [int]) { }", "there are no references"),
        ("fn f(mut x: int) { }", "let mut y = x"),
        ("fn f(x: int): int { x }", "fn name(a: int) -> int"),
        ("fn f(x: int[]) { }", "a list has a type like `[int]`"),
        ("fn f(int x) { }", "the name comes first"),
        ("fn f() { return 1 }", "to return a value, say its type"),
        ("fn f() -> Result<int, str> { Ok(1) }", "write `.Ok(x)`"),
        ("fn f(a: int) -> int { a }\nfn main() { print(f(a: 1)) }", "arguments have no names"),
        ("enum E { A }\nfn main() { print(E::A) }", "write a point"),
        ("struct A {\n    x: int\n    fn f() -> int { 1 }\n}", "`x.area()` calls `fn area(x: Shape)`"),
        ("struct A { x: int = 1 }", "fields have no default values"),
        ("fn f(x) { }", "every parameter needs its type"),
        ("fn main() -> int { 0 }", "write `fn main() { ... }`"),
        ("fn main() { x = 1 }", "let mut x = ..."),
        ("fn main() { do { } while true }", "if done { break }"),
        ("fn main() {\nlet mut m = {}\nm[\"a\"] = 1\n}", "an empty map is `let mut m: [str: int] = [:]`"),
        ("const N: int = 3", "fn limit() -> int { 10 }"),
        ("use std::fs;", "needs no import"),
        ("fn main(args: [str]) { }", "Env.args()"),
        ("fn main() {\nlet inputs = [1]\nprint(input)\n}", "did you mean `inputs`?"),
        ("enum Maybe { Some(int), None }\nfn main() { let m = .Some(1) }", "write the enum's name first, like `Shape.Some`"),
    ] {
        rejects(bad, hint);
    }
    let (_, _, err) = on("run", "fn main() { print([1, 2][0 - 1]) }");
    assert!(err.contains("The last one is `list[list.len() - 1]`"), "{err}");
}

#[test]
fn several_mistakes_at_once() {
    let code = "fn a() {\n    let x = 1 +\n}\n\nfn b() -> int {\n    if true {\n        return 1\n}\n\nfn c() { i++ }\n\nfn d() { }\n";
    let (_, _, err) = on("check", code);
    // `b` lacks a `}`, which shows at `c`; what is wrong in `c` itself still comes too.
    assert_eq!(err.matches("error: ").count(), 3, "{err}");
    for place in ["fire:3:1", "fire:10:1", "fire:10:12"] {
        assert!(err.contains(place), "{place}\n{err}");
    }
    let many: String = (0..14).map(|i| format!("fn f{i}() {{ let = 1 }}\n")).collect();
    let (_, _, err) = on("check", &many);
    assert!(err.matches("error: ").count() == 10 && err.contains("and 4 more errors"), "{err}");
}

#[test]
fn several_mistakes_in_one_function() {
    let code = r#"struct Person { name: str, age: int }
fn main() {
    let people = [Person { name: "Ada", age: 36 }]
    let sorted = people.sort()
    let names: [str] = []
    for p in sorted {
        names.push(p.name)
        names.push(p.nothing.at_all)
        total += p.age
    }
    let size = names.length
    if size > 3 { print(size + 1) }
    let twice = (x: int) => {
        let y = x.foo()
        y + 1
    }
    print(twice(2) + size)
    print(total + 1)
    for i in 0..3 {
        if i { print("a" - 1) }
    }
    print(sorted[0].name)
    let sum = 0.0
    for i in 0..3 { sum += i * 2 }
}
"#;
    let (_, _, err) = on("check", code);
    let found: Vec<&str> = err.lines().filter(|l| l.starts_with("error: ")).collect();
    // Nothing about `sorted[0]`, `size` or `y`: that only follows from the mistakes before it.
    let want = [
        "error: `[Person]` has no method `sort`",
        "error: `names` can't be changed",
        "error: unknown name `total`",
        "error: `[str]` has no field `length`",
        "error: `int` has no method `foo`",
        "error: expected `bool`, found `int`",
        "error: `sum` can't be changed",
        "error: can't use `+` on `float` and `int`",
    ];
    assert_eq!(found, want, "{err}");
}

#[test]
fn guide_by_topic() {
    let (ok, basics) = guide("");
    // Small models have room for 4096 tokens in all, of about 3 letters each here.
    assert!(ok && basics.len() < 6500, "the basics have {} bytes", basics.len());
    let topics = basics.split("with a `topic`: ").nth(1).unwrap();
    let topics: Vec<&str> = topics.split('`').skip(1).step_by(2).filter(|t| *t != ".exe").collect();
    assert!(topics.len() >= 13, "{topics:?}");
    let tools = include_str!("../src/tools.json");
    let mut titles = basics.matches("\n## ").count();
    for topic in &topics {
        let (ok, text) = guide(topic);
        let title = text.lines().next().unwrap().to_lowercase();
        assert!(ok && title.starts_with(&format!("## {topic}")), "{topic}: {title}");
        assert!(tools.contains(topic), "{topic} isn't in tools.json");
        titles += 1;
    }
    let (_, all) = guide("all");
    assert_eq!(all.matches("\n## ").count(), titles, "a topic isn't in the list at the end of the basics");

    let (ok, text) = guide("Fs.read_text");
    assert!(ok && text.contains("## Services") && text.contains("read_text(path) -> str?"), "{text}");
    assert_eq!(guide("sort_by()").1, guide("sort_by").1);
    assert!(guide("append").1.contains("list.push(x)"));
    assert_eq!(guide("json, bits").1.matches("## ").count(), 2);
    let (ok, text) = guide("nonsense");
    assert!(!ok && text.contains("says nothing about `nonsense`") && text.contains("types errors"), "{text}");
}
