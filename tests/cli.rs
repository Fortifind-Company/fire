//! The language itself.

mod common;

use common::*;

#[test]
fn arithmetic() {
    prints("print(1 + 2 * 3 - 4 / 2)", "5");
    prints("print(-7 / 2)\nprint(-7 % 3)", "-3\n-1");
    prints("print(1.5 * 2.0)\nprint(7.0 / 2.0)", "3.0\n3.5");
    prints("print(10 - 3 - 2)\nprint(!(1 < 2) || 3 >= 3)", "5\ntrue");
    prints("let a = 5\nlet b = a\n-1\nprint(b)", "5");
}

#[test]
fn strings() {
    prints(r#"let n = 3; print("a${n + 1}b ${"in${n}"} \${n}")"#, "a4b in3 ${n}");
    prints(r#"print("héllo".len()); print("a,b".split(",")); print("abc".chars().reverse().join(""))"#, "5\n[\"a\", \"b\"]\ncba");
    prints("let mut s = \"\"\nfor i in 0..3 { s += str(i) }\nprint(s)", "012");
}

#[test]
fn values_are_copied() {
    prints("let a = [1, 2]\nlet mut b = a\nb.push(3)\nb[0] = 9\nprint(a)\nprint(b)", "[1, 2]\n[9, 2, 3]");
    program(
        "struct P { xs: [int] }\nfn main() {\nlet mut p = P { xs: [1] }\nlet q = p\np.xs[0] += 4\np.xs.push(2)\nprint(p)\nprint(q)\n}",
        "P { xs: [5, 2] }\nP { xs: [1] }",
    );
    prints("let mut xs = [1, 2]\nfor x in xs { xs.push(x) }\nprint(xs)", "[1, 2, 1, 2]");
}

#[test]
fn loops_and_scopes() {
    prints("for i in 0..=5 { if i == 1 { continue }\nif i == 4 { break }\nprint(i) }", "0\n2\n3");
    prints("let x = 1\nif true { let x = 2; print(x) }\nprint(x)", "2\n1");
    prints("for i in 9223372036854775806..=9223372036854775807 { print(i) }", "9223372036854775806\n9223372036854775807");
}

#[test]
fn optionals() {
    prints("print(parse_int(\"4\") ?? 0)\nprint(parse_int(\"x\") ?? 0)\nprint([1].slice(0, 0))", "4\n0\n[]");
    program(
        "fn add(a: str, b: str) -> int? { some(parse_int(a)? + parse_int(b)?) }\nfn main() { print(add(\"1\", \"2\"))\nprint(add(\"1\", \"\")) }",
        "some(3)\nnone",
    );
    prints("let mut xs = [1]\nprint(xs.pop())\nprint(xs.pop())", "some(1)\nnone");
}

#[test]
fn matching() {
    program(
        "enum T { Leaf\nNode(T, int, T) }\nfn sum(t: T) -> int { match t { .Leaf => 0, .Node(l, n, r) => sum(l) + n + sum(r) } }\nfn main() { print(sum(.Node(.Node(.Leaf, 1, .Leaf), 2, .Leaf))) }",
        "3",
    );
    prints("match some(3) {\nsome(-1) => print(\"a\")\nsome(3) => print(\"b\")\n_ => print(\"c\")\n}", "b");
}

#[test]
fn match_must_be_complete() {
    let e = "enum E { A, B(bool), C(int?) }\n";
    rejects(&format!("{e}fn f(e: E) -> int {{ match e {{ .A => 1, .B(true) => 2, .C(_) => 3 }} }}"), "doesn't handle `.B(false)`");
    rejects(&format!("{e}fn f(e: E) -> int {{ match e {{ .A => 1, .B(_) => 2, .C(some(1)) => 3, .C(none) => 4 }} }}"), "doesn't handle `.C(some(_))`");
    rejects("fn f(n: int) -> int { match n { 1 => 1 } }", "doesn't handle `_`");
    rejects("fn f(n: bool) -> int { match n { true => 1, false => 2, _ => 3 } }", "can never match");
}

#[test]
fn type_errors() {
    rejects("fn main() { let x: int = \"a\" }", "expected `int`, found `str`");
    rejects("fn main() { print(1 + 2.0) }", "can't use `+` on `int` and `float`");
    rejects("fn main() { let x = 1\nx = 2 }", "`x` can't be changed");
    rejects("fn main() { let count = 1\nprint(cuont) }", "did you mean `count`?");
    rejects("fn f() -> int { \"a\" }", "should return `int`");
    rejects("fn f() -> int { 1; }", "remove the last `;`");
    rejects("fn f() -> int? { 1 }", "should return `int?`");
    rejects("fn f(a: int) {}\nfn main() { f() }", "takes 1 argument, not 0");
    rejects("struct P { x: int }\nfn main() { P {} }", "missing `x`");
    rejects("fn main() { break }", "only works inside a loop");
    rejects("fn a() { x }\nfn b() { y }", "unknown name `y`");
    rejects("fn a() {}\nfn a() {}", "already defined");
}

#[test]
fn syntax_errors() {
    rejects("fn main() { print(1", "expected `,` or `)`");
    rejects("fn main() { \"abc }", "never closed");
    rejects("fn main() { \"${1\" }", "never closed");
    rejects("fn main() { 1 2 }", "expected a new line or `;`");
    rejects("fn main() { 1 < 2 < 3 }", "can't be chained");
    rejects(&format!("fn main() {{ {}1{} }}", "(".repeat(5000), ")".repeat(5000)), "nested too deeply");
    rejects("fn main() { 99999999999999999999 }", "too large");
}

#[test]
fn runtime_errors() {
    stops("let z = 0\nprint(1 / z)", "division by zero");
    stops("print(9223372036854775807 + 1)", "too large for `int`");
    stops("print([1][1])", "index 1 is out of range: the list has 1 item");
    stops("let mut xs = [1]\nxs[-1] = 2", "index -1 is out of range");
    stops("panic(\"boom\")", "boom");
    stops("print((0.0 / 0.0).to_int())", "doesn't fit in `int`");
    let (ok, _, err) = on("run", "fn f(n: int) -> int { f(n + 1) }\nfn main() { print(f(0)) }");
    assert!(!ok && err.contains("too much recursion"), "{err}");
}

#[test]
fn services_must_be_provided() {
    let f = "fn f() -> int needs { Clock } { Clock.now_ms() }\n";
    rejects("fn f() -> int { Clock.now_ms() }", "needs the service `Clock`");
    rejects(&format!("{f}fn g() -> int {{ f() }}"), "`f` needs the service `Clock`");
    rejects(&format!("{f}test \"t\" {{ assert f() == 1 }}"), "`f` needs the service `Clock`");
    rejects(&format!("{f}test \"t\" {{ provide {{ FixedClock(1) }} {{ f() }}\nf() }}"), "needs the service `Clock`");
    rejects("service S { fn a() }\nfn main() needs { S } {}", "nothing can provide `S`");
    rejects("service S { fn a() }\nlayer L: S {}", "missing `fn a()`");
    rejects("service S { fn a() -> int }\nlayer L: S { fn a() -> str { \"\" } }", "doesn't match `S`");
}

#[test]
fn layers() {
    // Inner layers win, the outer one comes back afterwards, and state is kept per `provide`.
    program(
        "service N { fn next() -> int }
layer From(start: int): N { let mut n = start * 10
  fn next() -> int { n += 1; n } }
layer Twice: N needs { N } { fn next() -> int { N.next() + N.next() } }
fn go() needs { N } { print(N.next()) }
fn main() {
  for i in 0..2 { provide { From(1) } { go(); go() } }
  provide { From(2) } { provide { Twice } { go() }
    go()
    for i in 0..3 { provide { From(5) } { continue } }
    go() }
}",
        "11\n12\n11\n12\n43\n23\n24",
    );
}

#[test]
fn test_command() {
    let (ok, out, _) = on("test", "test \"good\" { assert 1 == 1 }\ntest \"bad\" { let x = 3\nassert x == 4 }");
    assert!(!ok);
    assert!(out.contains("ok      good") && out.contains("FAILED  bad"), "{out}");
    assert!(out.contains("assertion failed: 3 == 4") && out.contains("1 passed, 1 failed"), "{out}");
}

#[test]
fn prelude_layers() {
    let (ok, out, _) = on(
        "test",
        "test \"random\" { provide { SeededRandom(7) } {
  for i in 0..1000 { let n = Random.int(-3, 3)
    assert n >= -3 && n <= 3 } } }
test \"files\" { provide { MemFs } {
  assert Fs.read_text(\"a\") == none
  Fs.write_text(\"a\", \"1\"); Fs.write_text(\"a\", \"2\")
  assert Fs.read_text(\"a\") == some(\"2\") } }",
    );
    assert!(ok, "{out}");
}

#[test]
fn examples_pass() {
    for f in std::fs::read_dir("examples").unwrap() {
        let f = f.unwrap().path();
        if f.extension().is_none_or(|e| e != "kpp") {
            continue;
        }
        // These run until they are stopped, or need the internet or something else, so only their tests run here.
        let alone = ["site.kpp", "shop.kpp", "cafe.kpp", "tasks.kpp", "weather.kpp", "guard.kpp", "tidy.kpp", "computer.kpp", "linux.kpp", "notes.kpp", "piano.kpp", "python.kpp"].iter().any(|n| f.ends_with(n));
        for cmd in if alone { &["test"][..] } else { &["test", "run"] } {
            let mut args = vec![*cmd, f.to_str().unwrap()];
            if *cmd == "run" && f.ends_with("names.kpp") {
                // Fewer steps than it takes to learn well.
                args.push("20");
            }
            let o = kpp(&args, "50\n");
            assert!(o.status.success(), "{cmd} {f:?}\n{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr));
        }
    }
}

/// `kpp new` writes programs that work, and never over something else.
#[test]
fn templates() {
    let dir = std::env::temp_dir().join(format!("kpp-test-{}-new", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let list = String::from_utf8(kpp(&["new"], "").stdout).unwrap();
    for kind in ["landing", "dashboard", "settings", "editor"] {
        assert!(list.contains(kind));
        let file = dir.join(format!("my {kind}.kpp"));
        let name = file.to_str().unwrap();
        assert!(kpp(&["new", kind, name], "").status.success());
        let o = kpp(&["test", name], "");
        assert!(o.status.success(), "{kind}: {}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr));
        let text = std::fs::read_to_string(&file).unwrap();
        assert!(!text.contains("examples/"), "{kind}");
        let o = kpp(&["new", kind, name], "");
        assert!(!o.status.success() && String::from_utf8_lossy(&o.stderr).contains("is there already"));
        assert_eq!(std::fs::read_to_string(&file).unwrap(), text);
    }
    assert!(!kpp(&["new", "nothing"], "").status.success());
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn function_values() {
    prints("let double = (x: int) => x * 2\nprint(double(4))\nprint([1, 2].map(double))", "8\n[2, 4]");
    prints("let n = 10\nprint([1, 2, 3].filter(x => x > 1).map(x => \"${x + n}\"))", "[\"12\", \"13\"]");
    prints("print([1, 2, 3].fold(\"\", (s, x) => s + str(x)))", "123");
    prints("let xs = [3, 1, 2]\nprint(xs.sort_by(x => -x))\nprint(xs.any(x => x == 2))\nprint(xs.all(x => x > 1))\nprint(xs.find(x => x < 3))\nprint(some(2).map(x => x * 2.0.to_int()))",
        "[3, 2, 1]\ntrue\nfalse\nsome(1)\nsome(4)");
    // Copies are taken when the function value is made, through several levels.
    prints("let mut n = 1\nlet f = () => { let g = () => n; g() + n }\nn = 100\nprint(f())", "2");
    program("fn adder(n: int) -> fn(int) -> int { x => x + n }\nfn twice(f: fn(int) -> int, x: int) -> int { f(f(x)) }\nfn inc(x: int) -> int { x + 1 }
fn main() { print(adder(5)(1)); print(twice(adder(3), 0)); print(twice(inc, 0)); print(3.inc().inc()) }", "6\n6\n2\n5");
    program("struct Op { name: str, run: fn(int, int) -> int }\nfn main() { let o = Op { name: \"add\", run: (a, b) => a + b }\nprint(o.run(1, 2)) }", "3");
    program("fn main() { let f = (s: str) => { let n = parse_int(s)?; if n > 5 { return some(5) }\nsome(n) }\nprint(f(\"9\")); print(f(\"2\")); print(f(\"x\")) }", "some(5)\nsome(2)\nnone");
}

#[test]
fn function_value_errors() {
    rejects("fn main() { let mut n = 0\n[1].map(x => { n += x; n }) }", "can't be changed from inside a function value");
    rejects("fn main() { let f = x => x\nf(1) + \"a\" }", "can't use `+` on `int` and `str`");
    rejects("fn main() { let f = x => x.name }", "can't tell the type");
    rejects("fn main() { let f = (x, y) => x + y }", "can't tell the type");
    rejects("fn main() { [1].map((a, b) => a) }", "should take 1 parameter, not 2");
    rejects("fn main() { [1].filter(x => x) }", "expected `bool`, found `int`");
    rejects("fn main() { [[1]].sort_by(x => x) }", "can't sort by `[int]`");
    rejects("fn main() { let f = x => x(x) }", "can't tell the type");
    rejects("fn main() { while true { [1].map(x => { break; x }) } }", "only works inside a loop");
    stops("let xs = [0]\nprint(xs.map(x => 1 / x))", "in `function value`");
}

#[test]
fn function_values_keep_services() {
    program(
        "fn now() -> int needs { Clock } { Clock.now_ms() }
fn make() -> fn() -> int needs { Clock } { () => now() }
fn main() {
  let f = provide { FixedClock(7) } { make() }
  let g = provide { FixedClock(8) } { now }
  provide { FixedClock(9) } { print([f(), g(), now()]) }
}",
        "[7, 8, 9]",
    );
    rejects("fn f() -> fn() -> int { () => Clock.now_ms() }", "needs the service `Clock`");
    rejects("fn now() -> int needs { Clock } { 1 }\nfn f() -> fn() -> int { now }", "`now` needs the service `Clock`");
}

#[test]
fn maps() {
    prints("let mut m = [\"b\": 1, \"a\": 2]\nm[\"c\"] = 3\nm[\"a\"] += 10\nprint(m)\nprint(m.len())\nprint(m.keys())\nprint(m.values())",
        "[\"a\": 12, \"b\": 1, \"c\": 3]\n3\n[\"a\", \"b\", \"c\"]\n[12, 1, 3]");
    prints("let mut m = [1: [0]]\nlet old = m\nm[1].push(5)\nprint(m.get(1))\nprint(m.get(2))\nprint(m.remove(1))\nprint(m)\nprint(old[1])",
        "some([0, 5])\nnone\nsome([0, 5])\n[:]\n[0]");
    prints("let mut m = [:]\nm[some(2)] = 1\nm[none] = 2\nfor k, v in m { print(\"${k} ${v}\") }\nprint(m.has(none))", "none 2\nsome(2) 1\ntrue");
    prints("for i, c in \"ab\".chars() { print(\"${i}${c}\") }\nprint([1: 2, 3: 4] == [3: 4, 1: 2])", "0a\n1b\ntrue");
    stops("let m = [\"a\": 1]\nprint(m[\"b\"])", "the map has no key \"b\"");
    stops("let mut m = [1: 1]\nm[2] += 1", "the map has no key 2");
    rejects("fn main() { let m = [\"a\": 1, 2: 3] }", "expected `str`, found `int`");
    rejects("fn main() { for k in [1: 2] {} }", "for key, value in");
}

#[test]
fn generics() {
    let stack = "struct Stack<T> { items: [T] }
fn push<T>(s: Stack<T>, x: T) -> Stack<T> { Stack { items: s.items + [x] } }
fn last<T>(xs: [T]) -> T? { if xs.len() == 0 { none } else { some(xs[xs.len() - 1]) } }\n";
    program(&format!("{stack}fn main() {{ let s = Stack {{ items: [] }}\nlet t = s.push(1).push(2)\nprint(t)\nprint(last(t.items))\nprint(last([\"x\"])) }}"),
        "Stack { items: [1, 2] }\nsome(2)\nsome(\"x\")");
    rejects(&format!("{stack}fn main() {{ Stack {{ items: [1] }}.push(\"a\") }}"), "expected `int`, found `str`");
    rejects("fn f<T>(x: T) -> T { x + x }", "can't use `+` on `T`");
    rejects("fn f<T>(x: T) -> T { 1 }", "should return `T`");
    rejects("fn f<T, U>(x: T) -> U { x }", "should return `U`");
    rejects(&format!("{stack}fn f(s: Stack) {{}}"), "takes 1 type argument, not 0");
    let res = "enum Res<T, E> { Ok(T), Err(E) }\n";
    program(&format!("{res}fn parse(s: str) -> Res<int, str> {{ match parse_int(s) {{ some(n) => .Ok(n), none => .Err(\"bad ${{s}}\") }} }}
fn main() {{ for s in [\"1\", \"q\"] {{ print(match parse(s) {{ .Ok(n) => str(n + 1), .Err(e) => e }}) }} }}"), "2\nbad q");
    rejects(&format!("{res}fn f(r: Res<bool, int>) -> int {{ match r {{ .Ok(true) => 1, .Err(n) => n }} }}"), "doesn't handle `.Ok(false)`");
    rejects(&format!("{res}fn f() -> Res<int, str> {{ .Err(1) }}"), "expected `str`, found `int`");
}

#[test]
fn types_are_worked_out_later() {
    prints("let mut xs = []\nxs.push(1)\nprint(xs[0] + 1)", "2");
    rejects("fn main() { let mut xs = []\nxs.push(1)\nxs.push(\"a\") }", "expected `int`, found `str`");
    // A branch that never finishes must not decide the type.
    rejects("fn main() { let mut xs = [1].map(x => panic(\"\"))\nxs.push(1)\nxs.push(\"a\") }", "expected `int`, found `str`");
}

#[test]
fn property_tests() {
    // The smallest failing input is found, not just any.
    let shrinks = |code: &str, want: &str| {
        let (ok, out, err) = on("test", code);
        assert!(!ok && out.contains(want), "{code}\nwanted: {want}\ngot: {out}{err}");
        // The same inputs every time.
        let again = on("test", code).1;
        let inputs = |s: &str| s.lines().filter(|l| l.starts_with("  with")).collect::<Vec<_>>().join("\n");
        assert_eq!(inputs(&out), inputs(&again));
    };
    shrinks("test \"t\" (n: int) { assert n < 50 }", "with n = 50\n");
    shrinks("test \"t\" (n: int) { assert n > -7 }", "with n = -7\n");
    shrinks("test \"t\" (xs: [int]) { assert xs.len() < 3 }", "with xs = [0, 0, 0]\n");
    shrinks("test \"t\" (a: str, b: int) { assert !a.contains(\"x\") }", "with a = \"x\"\n  with b = 0\n");
    shrinks("test \"t\" (m: [str: bool]) { assert m.len() == 0 }", "with m = [\"\": false]\n");
    shrinks("test \"t\" (x: float) { assert x < 2.5 }", "with x = 3.0\n");
    shrinks("struct P { x: int, y: int? }\ntest \"t\" (p: P) { assert p.y == none }", "with p = P { x: 0, y: some(0) }\n");
    shrinks("enum T { Leaf, Node(T, int, T) }\nfn size(t: T) -> int { match t { .Leaf => 0, .Node(a, _, b) => size(a) + 1 + size(b) } }\ntest \"t\" (t: T) { assert size(t) < 2 }", "T.Node(");
    let (ok, out, _) = on("test", "test \"t\" (r: Result<int, str>, u: ()) { print(\"noise\")\nif r == Result.Ok(1) { return }\nassert r == r }");
    assert!(ok && out == "ok      t (100 runs)\n1 passed, 0 failed\n", "{out}");
    rejects("test \"t\" (f: fn(int) -> int) {}", "can't make up values of type `fn(int) -> int`");
    rejects("enum E { A([fn()]) }\ntest \"t\" (e: E) {}", "can't make up values");
    rejects("struct S { s: S }\ntest \"t\" (s: S) {}", "can't make up values");
    // A type that keeps growing must not hang the checker.
    let (ok, out, err) = on("test", "struct S<T> { s: S<[T]>?, n: int }\ntest \"t\" (s: S<int>) { assert s == s }");
    assert!(ok, "{out}{err}");
}

#[test]
fn type_parameter_limits() {
    program(
        "fn largest<T: Ord>(xs: [T]) -> T? { let mut best = none
  for x in xs { match best { none => best = some(x), some(b) => { if x > b { best = some(x) } } } }
  best }
fn add<T: Num>(a: T, b: T) -> T { if a < b { a + b } else { a * b - -b } }
fn sorted<T: Ord>(xs: [T]) -> [T] { xs.sort().sort_by(x => x) }
fn main() { print(largest([1, 3, 2])); print(largest([\"a\", \"b\"])); print(add(1.5, 2.0)); print(add(3, 2)); print(sorted([2, 1])) }",
        "some(3)\nsome(\"b\")\n3.5\n8\n[1, 2]",
    );
    let f = "fn big<T: Ord>(a: T, b: T) -> bool { a > b }\nfn sum<T: Num>(a: T, b: T) -> T { a + b }\n";
    rejects(&format!("{f}fn main() {{ big([1], [2]) }}"), "`big` needs `T: Ord`, but here it is `[int]`");
    rejects(&format!("{f}fn main() {{ sum(\"a\", \"b\") }}"), "`sum` needs `T: Num`");
    rejects(&format!("{f}fn g<U>(a: U) -> bool {{ big(a, a) }}"), "but here it is `U`");
    rejects(&format!("{f}fn g<U: Ord>(a: U) -> U {{ sum(a, a) }}"), "but here it is `U`");
    rejects(&format!("{f}fn main() {{ [[1]].fold([0], sum) }}"), "`sum` needs `T: Num`");
    rejects("fn f<T>(a: T) -> bool { a < a }", "`<T: Ord>`");
    rejects("fn f<T: Eq>(a: T) {}", "unknown limit");
    program(&format!("{f}fn g<U: Num>(a: U) -> bool {{ big(a, a) }}\nfn main() {{ print(g(1)) }}"), "false");
}

#[test]
fn results() {
    program(
        "fn num(s: str) -> Result<int, str> { match parse_int(s) { some(n) => .Ok(n), none => .Err(\"bad ${s}\") } }
fn add(a: str, b: str) -> Result<str, str> { let n = num(a)? + num(b)?
  .Ok(\"sum ${n}\") }
fn main() { print(add(\"1\", \"2\")); print(add(\"1\", \"x\"))
  let f = (s: str) => { let n = num(s)?; Result.Ok(n * 2) }
  print(f(\"4\")) }",
        "Result.Ok(\"sum 3\")\nResult.Err(\"bad x\")\nResult.Ok(8)",
    );
    let f = "fn num() -> Result<int, str> { .Ok(1) }\n";
    rejects(&format!("{f}fn g() -> int {{ num()? }}"), "needs a function that returns `Result<_, str>`");
    rejects(&format!("{f}fn g() -> Result<int, int> {{ .Ok(num()?) }}"), "needs a function that returns `Result<_, str>`");
    rejects(&format!("{f}fn g() -> int? {{ some(num()?) }}"), "needs a function that returns");
}

#[test]
fn more_methods() {
    prints("let s = \"héllo\"\nprint(s.slice(1, 3))\nprint(s.find(\"l\"))\nprint(s.find(\"z\"))\nprint(\"ab\".repeat(3))\nprint(\"a\\nb\\n\".lines())",
        "él\nsome(2)\nnone\nababab\n[\"a\", \"b\"]");
    prints("print([3, 1, 2].min())\nprint([\"a\", \"c\"].max())\nlet e: [int] = []\nprint(e.min())", "some(1)\nsome(\"c\")\nnone");
    stops("print(\"abc\".slice(2, 9))", "can't take 2 to 9");
    stops("print(\"abc\".repeat(-1))", "can't repeat this text -1 times");
    stops("print(\"abc\".repeat(9223372036854775807))", "can't repeat");
}

#[test]
fn program_arguments() {
    let run = |args: &[&str]| {
        let o = kpp(&[&["run", "examples/pages.kpp"], args].concat(), "");
        String::from_utf8(o.stdout).unwrap()
    };
    assert_eq!(run(&["101", "25"]), "101 rows need 5 pages\n");
    assert_eq!(run(&["-1", "25"]), "-1 is negative\n");
    program("fn main() needs { Env } { print(Env.args()); print(Env.get(\"\")); print(Env.get(\"A=B\")); print(Env.get(\"PATH\").is_some())
  provide { FixedEnv([\"x\"], [\"HOME\": \"/h\"]) } { print(Env.args()); print(Env.get(\"HOME\")) } }",
        "[]\nnone\nnone\ntrue\n[\"x\"]\nsome(\"/h\")");
}

#[test]
fn private_names() {
    let dir = std::env::temp_dir().join(format!("kpp-private-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let write = |name: &str, text: &str| std::fs::write(dir.join(name), text).unwrap();
    write("lib.kpp", "private fn help() -> int { 1 }\nprivate struct P { x: int }\nprivate fn main2() {}\nfn one() -> int { P { x: help() }.x }");
    // Both files have their own `help` and `P`.
    write("a.kpp", "import \"lib.kpp\"\nprivate fn help() -> int { 2 }\nstruct P { y: int }\nfn main() { print(one() + P { y: help() }.y * 10) }");
    write("b.kpp", "import \"lib.kpp\"\nfn main() { print(help()) }");
    write("c.kpp", "import \"lib.kpp\"\nfn f(p: P) {}");
    let go = |cmd: &str, f: &str| {
        let o = kpp(&[cmd, dir.join(f).to_str().unwrap()], "");
        (String::from_utf8(o.stdout).unwrap(), String::from_utf8(o.stderr).unwrap())
    };
    assert_eq!(go("run", "a.kpp"), ("21\n".into(), "".into()));
    assert!(go("check", "b.kpp").1.contains("`help` is private to another file"));
    assert!(go("check", "c.kpp").1.contains("`P` is private to another file"));
    std::fs::remove_dir_all(&dir).unwrap();
    rejects("private fn a() {}\nfn a() {}", "already defined");
    rejects("private test \"t\" {}", "can be private");
}

#[test]
fn imports() {
    let dir = std::env::temp_dir().join(format!("kpp-imports-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("sub")).unwrap();
    let write = |name: &str, text: &str| std::fs::write(dir.join(name), text).unwrap();
    // a and b import each other, and b's paths start from its own folder.
    write("a.kpp", "import \"sub/b.kpp\"\nimport \"sub/c.kpp\"\nfn a() -> int { 1 }\nfn main() { print(b() + c()) }\ntest \"mine\" { assert b() == 11 }");
    write("sub/b.kpp", "import \"../a.kpp\"\nimport \"c.kpp\"\nfn b() -> int { a() + c() }\nfn main() { print(\"wrong\") }\ntest \"theirs\" { assert false }");
    write("sub/c.kpp", "fn c() -> int { 10 }");
    write("bad.kpp", "import \"nope.kpp\"");
    write("uses_broken.kpp", "import \"broken.kpp\"\nfn main() {}");
    write("broken.kpp", "fn f() -> int { \"a\" }");
    let go = |cmd: &str, f: &str| {
        let o = kpp(&[cmd, dir.join(f).to_str().unwrap()], "");
        (String::from_utf8(o.stdout).unwrap(), String::from_utf8(o.stderr).unwrap())
    };
    assert_eq!(go("run", "a.kpp"), ("21\n".into(), "".into()));
    assert!(go("test", "a.kpp").0.ends_with("1 passed, 0 failed\n"));
    assert!(go("check", "bad.kpp").1.contains("can't import"));
    assert!(go("check", "uses_broken.kpp").1.contains("broken.kpp:1:17"));
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn repl_function_values() {
    let input = "import \"examples/lib/stats.kpp\"\ncount([1, 1])\nlet xs = []\nlet n = 2\nlet f = (x: int) => x * n\nf(4)\nfn g() -> int { 1 }\nfn g() -> int { 2 }\ng()\nx => x\n";
    let o = kpp(&[], input);
    let out = String::from_utf8(o.stdout).unwrap();
    let err = String::from_utf8(o.stderr).unwrap();
    assert_eq!(out, "[1: 2]: [int: int]\n8: int\n1: int\n<function>: fn(_) -> _\n", "{err}");
    assert!(err.contains("can't tell the type of `xs`") && err.contains("can't replace a function"), "{err}");
}

#[test]
fn repl() {
    let input = "let mut x = 2\nx += 3\nx\nfn f(n: int) -> int {\nn * x2\n}\nfn f(n: int) -> int {\nn * 2\n}\nf(x)\nlet y = 1 / 0\nx = 7; 1 / 0\nx\n\"hi\"\n[]\n:quit\n";
    let o = kpp(&[], input);
    let out = String::from_utf8(o.stdout).unwrap();
    let err = String::from_utf8(o.stderr).unwrap();
    assert_eq!(out, "5: int\n10: int\n5: int\n\"hi\": str\n[]: [_]\n", "{err}");
    assert!(err.contains("unknown name `x2`") && err.contains("division by zero"), "{err}");
}

/// Runs a program and compares everything it prints.
fn runs(code: &str, want: &str) {
    let (ok, out, err) = on("run", code);
    assert!(ok, "{err}");
    assert_eq!(out, want);
}

#[test]
fn changes_in_the_middle_of_an_expression() {
    runs(
        "fn main() {
    let mut xs = [1, 2]
    print(xs + (if xs.len() == 2 { xs.push(3)
        xs } else { [] }))
    let mut n = 1
    n += (if n == 1 { n = 10
        1 } else { 0 })
    print(n)
    let mut m = [\"a\": [1]]
    m[\"b\"] = m[\"a\"]
    m[\"b\"].push(2)
    print(m)
}",
        "[1, 2, 1, 2, 3]\n11\n[\"a\": [1], \"b\": [1, 2]]\n",
    );
}

#[test]
fn leaving_a_loop_from_inside_an_expression() {
    runs(
        "fn first(xs: [str]) -> str {
    for x in xs {
        let y = [x] + (if x == \"\" { continue } else { return x + \"!\" })
        print(y)
    }
    \"none\"
}
fn main() {
    print(first([\"\", \"a\", \"b\"]))
    for i in 9223372036854775806..=9223372036854775807 { print([i] + (if i % 2 == 0 { [0] } else { break })) }
}",
        "a!\n[9223372036854775806, 0]\n",
    );
}

#[test]
fn number_limits() {
    runs(
        "fn main() {
    let low = -9223372036854775807 - 1
    let m = -1
    print(low % m)
    let nan = 0.0 / 0.0
    print(\"${nan == nan} ${nan != nan} ${nan < 1.0} ${7 / -2} ${-7 % 3} ${7.5 % 2.0}\")
}",
        "0\nfalse true false -3 -1 1.5\n",
    );
    stops("let low = -9223372036854775807 - 1\nlet m = -1\nprint(low / m)", "too large for `int`");
    stops("let low = -9223372036854775807 - 1\nprint(-low)", "too large for `int`");
}

#[test]
fn long_literals() {
    let items: Vec<String> = (0..5000).map(|i| i.to_string()).collect();
    let pairs: Vec<String> = (0..500).map(|i| format!("\"k{i}\": \"v{i}\"")).collect();
    let code = format!(
        "fn main() {{\nlet xs = [{}]\nlet m = [{}]\nprint(xs.len() + xs[4999] + m.len())\nprint(m[\"k77\"])\n}}",
        items.join(", "),
        pairs.join(", ")
    );
    runs(&code, "10499\nv77\n");
}

#[test]
fn layer_variables_without_a_written_type() {
    let layer = "service Log { fn add(s: str) -> int }\nlayer Kept: Log {\n    let mut all = [\"start\"]\n    fn add(s: str) -> int { all.push(s)\n        all.len() }\n}\n";
    runs(&format!("{layer}fn main() {{ provide {{ Kept }} {{ Log.add(\"a\")\nprint(Log.add(\"b\")) }} }}"), "3\n");
    let (ok, _, err) = on("check", &layer.replace("[\"start\"]", "[]"));
    assert!(!ok && err.contains("can't tell the type of `all`"), "{err}");
}

#[test]
fn whole_numbers_as_text() {
    runs(
        "fn main() { print(\"${0} ${-7} ${10} ${9223372036854775807} ${-9223372036854775807 - 1}\") }",
        "0 -7 10 9223372036854775807 -9223372036854775808\n",
    );
}

#[test]
fn maps_stay_sorted() {
    runs(
        "enum Suit { Red(int), Blue }
fn main() {
    let mut m = [\"m\": 1, \"z\": 2]
    print(m)
    m[\"a\"] = 3
    m[\"q\"] = 4
    let copy = m
    m.remove(\"m\")
    m[\"b\"] = 5
    print(m.remove(\"zz\"))
    for k, v in m { m[\"new${k}\"] = v }
    print(m.keys())
    print(\"${copy} ${copy == [\"z\": 2, \"q\": 4, \"m\": 1, \"a\": 3]} ${copy == m}\")
    let mut big: [int: int] = [:]
    for i in 0..1000 { big[(i * 7919) % 1000] = i }
    for i in 0..990 { big.remove(i) }
    print(big.keys())
    print([Suit.Blue: 1, Suit.Red(2): 2, Suit.Red(1): 3, Suit.Red(2): 4])
    print([0.0: \"a\", 1.5: \"c\", -0.0: \"b\"].len())
    print([some([1]): 1, none: 2, some([0, 5]): 3])
    let mut nested = [[1: 1]: \"x\"]
    nested[[2: 2]] = \"y\"
    print(nested[[2: 2]] + (nested.get([3: 3]) ?? \"-\"))
}",
        "[\"m\": 1, \"z\": 2]\nnone\n[\"a\", \"b\", \"newa\", \"newb\", \"newq\", \"newz\", \"q\", \"z\"]
[\"a\": 3, \"m\": 1, \"q\": 4, \"z\": 2] true false\n[990, 991, 992, 993, 994, 995, 996, 997, 998, 999]
[Suit.Red(1): 3, Suit.Red(2): 4, Suit.Blue: 1]\n2\n[none: 2, some([0, 5]): 3, some([1]): 1]\ny-\n",
    );
}

#[test]
fn list_functions_with_known_and_unknown_functions() {
    // The same work with the function written in place, by name, and in a variable.
    let work = |inc: &str, big: &str, join: &str| {
        format!(
            "print(xs.map({inc}))\nprint(xs.filter({big}))\nprint(\"${{xs.any({big})}} ${{xs.all({big})}} ${{xs.find({big})}}\")\nprint(ws.fold(\"\", {join}))\nprint(none_yet.map({inc}).len())\nprint(none_yet.all({big}))\n"
        )
    };
    let code = format!(
        "fn inc(x: int) -> int {{ x + 1 }}
fn big(x: int) -> bool {{ x > 2 }}
fn join(a: str, b: str) -> str {{ a + b }}
fn main() {{
    let xs = [1, 2, 3, 4]
    let ws = [\"a\", \"b\", \"c\"]
    let none_yet: [int] = []
    let f = inc
    let g = big
    let h = join
{}{}{}}}",
        work("x => x + 1", "x => x > 2", "(a, b) => a + b"),
        work("inc", "big", "join"),
        work("f", "g", "h")
    );
    runs(&code, &"[2, 3, 4, 5]\n[3, 4]\ntrue false some(3)\nabc\n0\ntrue\n".repeat(3));
}

#[test]
fn functions_written_in_place() {
    runs(
        "struct P { a: int, l: [int] }
service Count { fn go(xs: [int]) -> [int]
fn add(n: int) -> int }
layer Real: Count {
    let mut at = 10
    let mut seen: [int] = []
    fn add(n: int) -> int { at += n
        seen.push(at)
        at }
    fn go(xs: [int]) -> [int] { let old = xs.map(x => x + at + seen.len())
        at = 0
        old }
}
fn early(xs: [int]) -> [int?] { xs.map(x => { if x == 2 { return none }
    some(x) }) }
fn main() {
    let k = 5
    let words = [\"x\"]
    print([1, 2].map(x => [x, k] + [words.len()]))
    print([[1, 2], [3]].map(ys => ys.map(y => y * k).fold(0, (a, b) => a + b)))
    print([3, 1].fold([0], (all, x) => all + [x]))
    print([P { a: 1, l: [1] }, P { a: 2, l: [] }].filter(p => p.l.len() == 0).map(p => p.a))
    print(early([1, 2, 3]))
    print([\"a\", \"bb\"].find(w => w.len() == 2))
    print([1.5, 2.5].fold(0.0, (a, b) => a + b))
    provide { Real } {
        print([1, 2, 3].map(x => Count.add(x)))
        print(Count.go([0, 0]))
        print(Count.add(1))
    }
}",
        "[[1, 5, 1], [2, 5, 1]]\n[15, 15]\n[0, 3, 1]\n[2]\n[some(1), none, some(3)]\nsome(\"bb\")\n4.0\n[11, 13, 16]\n[19, 19]\n1\n",
    );
    let (ok, _, err) = on("run", "fn main() { print([2, 1, 0].map(x => 10 / x)) }");
    assert!(!ok && err.contains("division by zero") && err.contains("in `function value`, called at"), "{err}");
}

#[test]
fn changed_copies() {
    let types = "struct P { a: int, b: str, c: [int] }\nstruct G<T> { x: T, y: int }\n";
    program(
        &format!("{types}fn make() -> P {{ print(\"made\")\n P {{ a: 1, b: \"b\", c: [1] }} }}
fn main() {{
    let p = make()
    print(P {{ ..p, a: p.a + 1 }})
    print(P {{ ..make(), c: p.c + [2], b: \"new\" }})
    print(P {{ ..p }} == p)
    let g = G {{ x: some(1), y: 2 }}
    print(G {{ ..g, x: none }})
    print([1, 2].map(n => P {{ ..p, a: n }}.a))
}}"),
        "made\nP { a: 2, b: \"b\", c: [1] }\nmade\nP { a: 1, b: \"new\", c: [1, 2] }\ntrue\nG { x: none, y: 2 }\n[1, 2]",
    );
    let bad = |body: &str, want: &str| rejects(&format!("{types}fn main() {{ let p = P {{ a: 1, b: \"\", c: [] }}\n{body} }}"), want);
    bad("print(P { ..1, a: 2 })", "expected");
    bad("print(P { ..p, d: 2 })", "`P` has no field `d`");
    bad("print(P { ..p, a: 1, b: \"\", c: [] })", "`..` does nothing");
    bad("print(P { a: 1, ..p, ..p })", "expected");
    bad("print({ ..p })", "User { ..old, age: 3 }");
}

#[test]
fn json_of_any_type() {
    program(
        "struct User { name: str, age: int }
struct Pair<A, B> { a: A, b: B }
enum Tree<T> { Leaf, Node([Tree<T>], T) }
fn read<T: Json>(text: str) -> Result<T, str> { from_json(text) }
fn both<A: Json, B: Json>(text: str) -> Result<Pair<B, [A]>, str> { read(text) }
fn like<T: Json>(x: T) -> fn(str) -> Result<T, str> { text => read(text) }
fn deep<T: Json>(n: int, x: T) -> Result<T, str> { if n == 0 { read(to_json(x)) } else { deep(n - 1, x) } }
fn main() {
    let user: Result<User, str> = read(\"{\\\"name\\\": \\\"Ada\\\", \\\"age\\\": 1}\")
    print(user)
    let pair: Result<Pair<str?, [bool]>, str> = both(\"{\\\"b\\\": [true]}\")
    print(pair)
    let tree: Result<Tree<int>, str> = both(\"{\\\"a\\\": {\\\"Node\\\": [[\\\"Leaf\\\"], 3]}, \\\"b\\\": []}\").pick(1)
    print(tree)
    for text in [\"2\", \"\\\"x\\\"\"] { print(like(1)(text)) }
    print(like([\"a\"])(\"[\\\"b\\\"]\"))
    print(deep(3, some(User { name: \"Bo\", age: 2 })))
}
fn pick<T>(r: Result<Pair<T, [int]>, str>, n: int) -> Result<T, str> {
    match r { .Ok(p) => .Ok(p.a), .Err(e) => .Err(e) }
}",
        "Result.Ok(User { name: \"Ada\", age: 1 })
Result.Ok(Pair { a: none, b: [true] })
Result.Ok(Tree.Node([Tree.Leaf], 3))
Result.Ok(2)
Result.Err(\"expected a whole number, found a text\")
Result.Ok([\"b\"])
Result.Ok(some(User { name: \"Bo\", age: 2 }))",
    );
    let read = "fn read<T: Json>(t: str) -> Result<T, str> { from_json(t) }\n";
    let bad = |rest: &str, want: &str| rejects(&format!("{read}{rest}"), want);
    rejects("fn read<T>(t: str) -> Result<T, str> { from_json(t) }\nfn main() {}", "allow it with a limit: `<T: Json>`");
    bad("fn more<T>(t: str) -> Result<T, str> { read(t) }\nfn main() {}", "allow it with a limit");
    bad("struct A { f: fn() -> int }\nfn main() { let a: Result<A, str> = read(\"\") }", "a function can't be turned into JSON");
    bad("fn main() { print(read(\"1\")) }", "can't tell which type to read here");
    bad("fn main() { let f = read\nprint(1) }", "wrap it: `x => read(x)`");
}

#[test]
fn math() {
    prints("print(2.0.pow(10.0))\nprint(1.0.exp().ln())\nprint([0.0.sin(), 0.0.cos(), 0.0.tan(), 0.0.tanh(), 1.5.ceil(), (-1.5).ceil()])\nprint(((1.0.atan2(1.0) * 4.0 - 3.14159265358979).abs() < 0.000001))\nprint((-1.0).ln() == 0.0)",
        "1024.0\n1.0\n[0.0, 1.0, 0.0, 0.0, 2.0, -1.0]\ntrue\nfalse");
    prints("print([1.0, 4.0].map(x => x.pow(0.5)))\nlet x = 0.5\nprint((x.asin().sin() - x).abs() + (x.acos().cos() - x).abs() + (x.atan().tan() - x).abs() < 0.000001)", "[1.0, 2.0]\ntrue");
}

/// The guide is what AI models learn from, so all of its programs must work.
/// What the website says is true: its programs work, and print what it shows.
#[test]
fn website() {
    let read = |name: &str| std::fs::read_to_string(format!("website/{name}")).unwrap().replace("\r\n", "\n");
    let run = |args: &[&str]| {
        let o = kpp(args, "Ada\n");
        let text = String::from_utf8_lossy(&o.stdout).to_string() + &String::from_utf8_lossy(&o.stderr);
        (o.status.success(), text.replace("\r\n", "\n"))
    };
    for name in ["main", "blaze", "colors", "docs", "markdown", "samples/needs"] {
        let (ok, text) = run(&["test", &format!("website/{name}.kpp")]);
        assert!(ok && !text.contains("0 passed"), "{name}: {text}");
    }
    for name in ["web", "windows", "hello", "database", "learn"] {
        if name == "windows" && !cfg!(windows) {
            continue;
        }
        let (ok, text) = run(&["check", &format!("website/samples/{name}.kpp")]);
        assert!(ok, "{name}: {text}");
    }
    for name in ["database", "learn"] {
        assert_eq!(run(&["run", &format!("website/samples/{name}.kpp")]), (true, read(&format!("samples/{name}.txt"))));
    }
    // The error, but for the folder in it.
    let (ok, text) = run(&["check", "website/samples/forgot.kpp"]);
    assert!(!ok);
    assert_eq!(text.replace("website/samples/", ""), read("samples/forgot.txt"));

    // The times are the ones in the README: K++, Python, Node.
    let readme = std::fs::read_to_string("README.md").unwrap();
    let times: Vec<Vec<u32>> = (readme.lines().filter(|l| l.starts_with("| ") && l.matches('|').count() == 5))
        .map(|l| l.split('|').filter_map(|c| c.trim().parse().ok()).collect::<Vec<u32>>())
        .filter(|t| t.len() == 3)
        .collect();
    assert_eq!(times.len(), 6);
    for t in times {
        let want = format!("kpp: {}, node: {}, python: {} }}", t[0], t[2], t[1]);
        assert!(read("main.kpp").contains(&want), "{want}");
    }

    let folder = std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("website");
    let (ok, text) = run(&["run", "website/main.kpp", "build", folder.to_str().unwrap()]);
    assert!(ok, "{text}");
    let page = std::fs::read_to_string(folder.join("index.html")).unwrap();
    assert!(page.contains(&format!("Download K++ {}", env!("CARGO_PKG_VERSION"))));
    // The picture in the tab is the logo.
    assert!(page.contains("rel='icon' href='data:image/svg+xml,%3Csvg") && page.contains("%23d43d0f"));
    assert!(folder.join("blaze.png").exists() && folder.join("coffee.png").exists());
    // Every library that it names is there, and none is missing.
    let names: Vec<&str> = page.split("<dt>").skip(1).map(|p| p.split('<').next().unwrap()).filter(|n| !["K++", "Node", "Python"].contains(n)).collect();
    assert_eq!(names.len(), 14, "{names:?}");
    for name in names {
        let (ok, _, err) = on("check", &format!("import \"{name}\"\nfn main() {{ }}"));
        assert!(ok, "{name}: {err}");
    }

    // Every topic of the guide has a page in the docs with the same name.
    let guide = kpp(&["guide", "nothing-like-this"], "").stdout;
    let topics = String::from_utf8(guide).unwrap().split("Topics: ").nth(1).unwrap().trim().to_string();
    assert!(topics.split(' ').count() > 20, "{topics}");
    for topic in topics.split(' ').chain(["", "language"]) {
        let page = std::fs::read_to_string(folder.join("docs").join(topic).join("index.html")).expect(topic);
        assert!(page.contains("<h1>") && page.contains("aria-current='page'"), "{topic}");
        // Nothing of the Markdown is left over.
        let words = page.split("<article>").nth(1).unwrap().split("<figure").map(|p| p.split("</figure>").last().unwrap()).collect::<String>();
        assert!(!words.contains("**") && !words.contains("```") && !words.contains("]("), "{topic}");
    }
}

/// The programs in the docs do what the docs say, down to the letter.
#[test]
fn docs() {
    let text = std::fs::read_to_string("website/docs.md").unwrap().replace("\r\n", "\n");
    let folder = std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("docs");
    std::fs::create_dir_all(&folder).unwrap();
    let run = |args: &[&str], input: &str| {
        let mut child = std::process::Command::new(env!("CARGO_BIN_EXE_kpp"))
            .args(args)
            .current_dir(&folder)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        std::io::Write::write_all(&mut child.stdin.take().unwrap(), input.as_bytes()).unwrap();
        let o = child.wait_with_output().unwrap();
        (String::from_utf8(o.stdout).unwrap() + &String::from_utf8(o.stderr).unwrap()).replace("\r\n", "\n")
    };
    // The kind of every block of code, and what is in it.
    let blocks: Vec<(&str, &str)> = text.split("\n```").skip(1).step_by(2).map(|b| b.split_once('\n').unwrap_or((b, ""))).collect();
    let mut compared = 0;
    for (i, (kind, code)) in blocks.iter().enumerate() {
        if kind.ends_with(".kpp") {
            std::fs::write(folder.join(kind), code).unwrap();
        } else if *kind == "output" {
            let (before, command) = blocks[i - 1];
            assert_eq!(before, "terminal");
            let args: Vec<&str> = command.trim().split(' ').collect();
            assert_eq!(args[0], "kpp");
            // Apps have no ending in their name on Linux.
            let code = if cfg!(windows) { code.to_string() } else { code.replace(".exe", "") };
            assert_eq!(run(&args[1..], "").trim_end(), code.trim_end(), "{command}");
            compared += 1;
        } else if *kind == "prompt" {
            let typed: String = code.lines().filter_map(|l| l.strip_prefix("kpp> ")).map(|l| format!("{l}\n")).collect();
            let shown: Vec<&str> = code.lines().filter(|l| !l.starts_with("kpp> ")).collect();
            assert_eq!(run(&[], &typed).lines().collect::<Vec<_>>(), shown);
            compared += 1;
        }
    }
    assert!(compared >= 6, "{compared}");

    // Every command has a part, and the services that it names for `--allow` are the real ones.
    let help = String::from_utf8(kpp(&["help"], "").stdout).unwrap();
    for name in help.lines().filter_map(|l| l.strip_prefix("  kpp ")).filter_map(|l| l.split(' ').find(|w| !w.is_empty())) {
        assert!(name == "version" || name == "start" || text.contains(&format!("\n### kpp {name}\n")), "{name}");
    }
    let table = text.split("| Name | What it allows |").nth(1).unwrap().split("\n\n").next().unwrap();
    let names: Vec<&str> = table.lines().filter_map(|l| l.strip_prefix("| `")).map(|l| l.split('`').next().unwrap()).collect();
    assert_eq!(names.len(), 8);
    assert!(kpp(&["mcp", "--allow", &names.join(",")], "").status.success(), "{names:?}");
}

#[test]
fn extension() {
    let o = kpp(&["test", "tools/extension.kpp"], "");
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stdout));
    let file = std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("kpp.vsix");
    let o = kpp(&["run", "tools/extension.kpp", file.to_str().unwrap()], "");
    assert!(o.status.success() && String::from_utf8_lossy(&o.stdout).starts_with("made "));
    assert!(std::fs::read(&file).unwrap().starts_with(b"PK\x03\x04"));
    let read = |name: &str| std::fs::read_to_string(name).unwrap().replace("\r\n", "\n");
    assert_eq!(read("assets/logo.svg"), read("editors/vscode/kpp.svg"));
}

/// The notices are for the packages that are really built in. If this fails: `kpp run tools/notices.kpp`.
#[test]
fn notices() {
    let o = kpp(&["test", "tools/notices.kpp"], "");
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stdout));

    let read = |name: &str| std::fs::read_to_string(name).unwrap().replace("\r\n", "\n");
    // They are in `kpp` itself, so that no copy is without them.
    let o = kpp(&["licenses"], "");
    let shown = String::from_utf8(o.stdout).unwrap().replace("\r\n", "\n");
    assert!(o.status.success() && o.stderr.is_empty());
    assert!(shown.starts_with(read("LICENSE").trim_end()) && shown.trim_end().ends_with(read("THIRD-PARTY-NOTICES.txt").trim_end()));

    let (text, lock, cargo) = (read("THIRD-PARTY-NOTICES.txt"), read("Cargo.lock"), read("Cargo.toml"));
    let locked: Vec<(&str, &str)> = (lock.split("[[package]]").skip(1))
        .map(|p| {
            let field = |name: &str| p.split(&format!("\n{name} = \"")).nth(1).unwrap().split('"').next().unwrap();
            (field("name"), field("version"))
        })
        .collect();
    // Those of Rust's own library aren't in Cargo.lock.
    let listed: Vec<&str> = (text.lines().take_while(|l| !l.starts_with("====")).filter(|l| l.starts_with("- ") && !l.contains("Rust's library") && !l.contains("public domain")))
        .map(|l| l[2..].split(" (").next().unwrap())
        .collect();
    assert!(listed.len() > 100, "{listed:?}");
    for package in &listed {
        assert!(locked.iter().any(|(name, version)| *package == format!("{name} {version}")), "{package} isn't in Cargo.lock");
    }
    for line in cargo.split("[dependencies]\n").nth(1).unwrap().lines().filter(|l| l.contains(" = ")) {
        let name = line.split(" = ").next().unwrap();
        assert!(listed.iter().any(|p| p.split(' ').next() == Some(name)), "{name} is missing");
    }
}

#[test]
fn guide_programs() {
    let guide = String::from_utf8(kpp(&["guide", "all"], "").stdout).unwrap();
    let programs: Vec<&str> = guide.split("```kpp\n").skip(1).map(|p| p.split("```").next().unwrap()).collect();
    assert!(programs.len() >= 5);
    for code in programs {
        let (ok, out, err) = on("test", code);
        assert!(ok, "{out}{err}\n{code}");
        if code.contains("fn main()") && !code.contains("Console") {
            let (ok, _, err) = on("run", code);
            assert!(ok, "{err}\n{code}");
        }
    }
}

#[test]
fn hints_for_other_languages() {
    let hint = |body: &str, want: &str| {
        let (ok, _, err) = on("check", &format!("enum Color {{ Red, Blue }}\nfn main() {{\n{body}\n}}"));
        assert!(!ok && err.contains(want), "{body}\n{err}");
    };
    hint("let xs = [2, 1]\nxs.sort()\nprint(xs)", "changes nothing");
    hint("if let some(x) = some(1) { print(x) }", "match x { some(v)");
    hint("let mut i = 0\ni++", "x += 1");
    hint("print(true and false)", "write `&&`");
    hint("print(not true)", "write `!`");
    hint("let m = {\"a\": 1}", "a map is written");
    hint("let t = (1, 2)", "there are no tuples");
    hint("print(1 as float)", "to_float");
    hint("print([1].join(\",\"))", "turn the items into text first");
    hint("print([1].length())", "x.len()");
    hint("print([1].blah())", "it has: len push");
    hint("print(Red)", "write `Color.Red`");
    hint("let c = ctypes.CDLL(\"x\")", "a library in C is a service");
    hint("let c = np.zeros(3)", "import \"python\"");
    hint("# note", "a comment starts with");
    hint("let x: string = \"a\"", "text has the type `str`");
}
