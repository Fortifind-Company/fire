//! Libraries in other languages. The one for these tests is made with `rustc`, which is there
//! whenever these tests are.

mod common;

use common::*;
use std::path::PathBuf;
use std::process::Command;
use std::sync::OnceLock;

/// The folder with the libraries of the tests.
fn folder() -> &'static PathBuf {
    static MADE: OnceLock<PathBuf> = OnceLock::new();
    MADE.get_or_init(|| {
        // In the folder of the build, so that every run uses the same one.
        let folder = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("native");
        std::fs::create_dir_all(&folder).unwrap();
        for source in ["tests/native/shapes.rs", "examples/native/fractal.rs"] {
            let mut rustc = Command::new("rustc");
            rustc.args(["--edition", "2024", "--crate-type", "cdylib", "-O", "-A", "warnings", source, "--out-dir"]);
            assert!(rustc.arg(&folder).status().unwrap().success(), "{source}");
        }
        folder
    })
}

/// A service from the library of the tests.
fn service(inside: &str) -> String {
    let path = folder().join("shapes").display().to_string().replace('\\', "/");
    format!("service S from \"{path}\" {{\n{inside}\n}}\n")
}

fn with(inside: &str, body: &str, want: &str) {
    program(&format!("{}fn main() needs {{ S }} {{\n{body}\n}}", service(inside)), want);
}

fn fails(inside: &str, body: &str, want: &[&str]) {
    let code = format!("{}fn main() needs {{ S }} {{\n{body}\n}}", service(inside));
    let (ok, out, err) = on("run", &code);
    assert!(!ok && want.iter().all(|w| err.contains(w)), "{code}\nwanted: {want:?}\ngot: {out}{err}");
    assert!(!err.contains("panicked"), "{err}");
}

/// The declaration in this service is wrong.
fn no_service(inside: &str, want: &str) {
    rejects(&format!("struct Own {{ a: int }}\nservice S from \"c\" {{\n{inside}\n}}\nfn main() {{}}"), want);
}

#[test]
fn numbers() {
    let all = "fn many(a: i8, b: u8, c: i16, d: u16, e: i32, f: u32, g: i64, h: f32, i: f64, j: bool) -> f64
        fn i8_of(x: i32) -> i8  fn u8_of(x: i32) -> u8  fn i16_of(x: i32) -> i16  fn u16_of(x: i32) -> u16
        fn u32_of(x: i32) -> u32  fn same(x: u64) -> u64  fn signed(x: i64) -> i64 = \"same\"  fn half(x: f32) -> f32  fn flip(x: bool) -> bool".replace("  fn", "\nfn");
    // The first call goes another way than the ones after it.
    with(&all, "for i in 0..3 {
        print(S.many(-1, 200, -300, 60000, -5, 4000000000, 7, 0.5, 0.25, true))
        print([S.i8_of(-1), S.u8_of(-1), S.i16_of(-1), S.u16_of(-1), S.u32_of(-1), S.i8_of(127), S.u8_of(256)])
        print(\"${S.same(-1)} ${S.signed(-9223372036854775807)} ${S.half(3.0)} ${S.flip(true)} ${S.flip(false)}\")
    }", &["4000060901.75\n[-1, 255, -1, 65535, 4294967295, 127, 0]\n-1 -9223372036854775807 1.5 false true"; 3].join("\n"));
    for (f, bad) in [("i8", 128), ("i8", -129), ("u8", 256), ("u8", -1), ("i16", 32768), ("u16", 65536), ("u32", -1), ("i32", 1i64 << 31), ("u32", 1 << 32)] {
        let good = if bad < 0 { bad + 1 } else { bad - 1 };
        let inside = format!("fn same(x: {f}) -> u64");
        with(&inside, &format!("S.same({good})\nS.same({good})\nprint(1)"), "1");
        // It is checked in the first call and in later ones.
        fails(&inside, &format!("S.same({bad})"), &[&format!("`x` of `S.same`: {bad} doesn't fit into `{f}`")]);
        fails(&inside, &format!("S.same(1)\nlet mut n = {bad}\nS.same(n)"), &[&format!("{bad} doesn't fit into `{f}`")]);
    }
    fails("fn same(x: u32) -> u64", "S.same(-1)", &["declare it as `i32`"]);
}

#[test]
fn structs() {
    let all = "struct S1 { a: u8 }
        struct S3 { a: u8, b: u8, c: u8 }
        struct S4 { a: i16, b: i16 }
        struct S8 { x: f32, y: f32 }
        struct S24 { x: f64, y: f64, z: f64 }
        struct Mixed { kind: u8, size: f64, name: [u8; 8], marks: [i32; 3], at: S8, label: str }
        fn s1(v: S1) -> S1\nfn s3(x: i32, v: S3) -> S3\nfn s4(v: S4) -> S4\nfn s8(v: S8, k: f32) -> S8\nfn s24(v: S24, k: f64) -> S24
        fn mixed_size() -> u64\nfn mixed_sum(m: ref Mixed) -> f64\nfn mixed_fill(m: mut Mixed)
        fn sum_points(p: [S8], n: i32) -> f64\nfn grow(p: mut [S8], n: i32)";
    with(all, "print(S.s1(S1 { a: 41 }))
        print(S.s3(5, S3 { a: 1, b: 2, c: 3 }))
        print(S.s4(S4 { a: 1, b: -2 }))
        print(S.s8(S8 { x: 1.5, y: 2.0 }, 2.0))
        print(S.s24(S24 { x: 1.5, y: 2.0, z: 3.0 }, 2.0))",
        "S1 { a: 42 }\nS3 { a: 3, b: 2, c: 6 }\nS4 { a: -2, b: 1 }\nS8 { x: 3.0, y: 4.0 }\nS24 { x: 3.0, y: 4.0, z: 6.0 }");
    let cut = "struct S1 { a: u8 }\nstruct S12 { x: f32, y: f32, z: f32 }\nstruct S16 { x: f64, y: f64 }\nstruct Half { x: f64, n: i32 }\nstruct Two { a: i64, b: i64 }\nstruct S24 { x: f64, y: f64, z: f64 }
        fn s12(v: S12) -> S12\nfn s16(v: S16) -> S16\nfn half_of(v: Half) -> Half\nfn two(v: Two) -> Two
        fn crowded(a: i64, b: i64, c: i64, d: i64, e: i64, v: Two, last: i64, w: S24, end: i64) -> i64
        fn hand_over(f: fn(S16, Half, S24, S1) -> f64) -> f64";
    with(cut, "print(S.s12(S12 { x: 1.0, y: 2.0, z: 3.0 }))
        print(S.s16(S16 { x: 1.5, y: 2.5 }))\nprint(S.half_of(Half { x: 3.0, n: 8 }))\nprint(S.two(Two { a: -1, b: 5 }))
        print(S.crowded(1, 1, 1, 1, 1, Two { a: 2, b: 3 }, 4, S24 { x: 1.0, y: 2.0, z: 3.0 }, 7))
        print(S.hand_over((a, b, c, d) => a.x + a.y * 2.0 + b.x + b.n.to_float() + c.x + c.y + c.z + d.a.to_float()))",
        "S12 { x: 3.0, y: 2.0, z: 1.0 }\nS16 { x: 2.5, y: 1.5 }\nHalf { x: 1.5, n: 4 }\nTwo { a: 5, b: -1 }\n7064325\n172.5");
    with(all, "print(S.mixed_size() == c_size(Mixed))
        let m = Mixed { kind: 1, size: 0.5, name: \"\\nb\".to_bytes(), marks: [1, 2], at: S8 { x: 1.0, y: 1.0 }, label: \"hey\" }
        print(S.mixed_sum(m))
        let mut got = m
        S.mixed_fill(mut got)
        print(got)
        print(\"${m.kind} ${m.marks} ${m.label}\")
        print(c_zero(Mixed))",
        "true\n19.5\nMixed { kind: 200, size: 1.5, name: bytes(6669726500000000), marks: [0, -7, 0], at: S8 { x: 0.0, y: 2.5 }, label: \"from C\" }
1 [1, 2] hey\nMixed { kind: 0, size: 0.0, name: bytes(0000000000000000), marks: [0, 0, 0], at: S8 { x: 0.0, y: 0.0 }, label: \"\" }");
    with(all, "let mut p = [S8 { x: 1.0, y: 2.0 }, S8 { x: 3.0, y: 4.0 }]\nlet before = p\nprint(S.sum_points(p, 2))\nS.grow(mut p, 2)\nprint(\"${p[0].x} ${p[1].x} ${before[0].x}\")\nlet mut none_at_all: [S8] = []\nS.grow(mut none_at_all, 0)\nprint(none_at_all)",
        "10.0\n2.0 4.0 1.0\n[]");
    fails(all, "S.mixed_sum(Mixed { kind: 1, size: 0.5, name: new_bytes(9), marks: [], at: S8 { x: 1.0, y: 1.0 }, label: \"\" })", &["`name` in `Mixed`: C has room for 8 items here, not 9"]);
    fails(all, "S.mixed_sum(Mixed { kind: 1, size: 0.5, name: new_bytes(0), marks: [1, 1 << 40], at: S8 { x: 1.0, y: 1.0 }, label: \"\" })", &["`marks` in `Mixed`: item 1: 1099511627776 doesn't fit into `i32`"]);
}

#[test]
fn texts_and_null() {
    let all = "fn name_of(i: i32) -> str?\nfn sure(i: i32) -> str = \"name_of\"\nfn wide_name() -> wstr\nfn total(words: [str], n: i32) -> i32
        fn nowhere(real: bool) -> Ptr?\nfn somewhere(real: bool) -> Ptr = \"nowhere\"\nfn next(n: mut i32?) -> i32\nfn next_of_none(n: Ptr?) -> i32 = \"next\"";
    with(all, "print([S.name_of(1), S.name_of(5)])\nprint(S.sure(0))\nprint(S.wide_name())\nprint(S.total([\"one\", \"zwölf\", \"\"], 3))
        for i in 0..2 { print(\"${S.nowhere(false).is_none()} ${S.somewhere(true).address != 0}\") }
        let mut n = some(4)\nprint(S.next(mut n))\nprint(n)\nn = none\nprint(S.next(mut n))\nprint(n)\nprint(S.next_of_none(none))",
        "[some(\"one\"), none]\nzero\nfün\n9\ntrue true\ntrue true\n5\nsome(5)\n-1\nnone\n-1");
    fails(all, "S.sure(9)", &["`S.name_of` returned NULL", "declare it with `-> str?` and handle `none`"]);
    fails(all, "S.somewhere(true)\nS.somewhere(false)", &["`S.nowhere` returned NULL", "-> Ptr?"]);
    fails(all, "S.total([\"a\\0b\"], 1)", &["zero character inside"]);
}

#[test]
fn changed_values() {
    let all = "fn fill(to: mut bytes, n: i32, with: u8)\nfn doubled(to: mut floats, n: i32)\nfn swap(a: mut i32, b: mut i32)\nfn next(n: mut i32) -> i32";
    // Copies made before don't change with it.
    with(all, "let mut a = new_bytes(3)\nlet b = a\nS.fill(mut a, 2, 7)\nprint(\"${a} ${b}\")
        let mut f = [1.5, 2.0].to_floats()\nlet g = f\nS.doubled(mut f, 2)\nprint(\"${f.to_list()} ${g.to_list()}\")
        let mut x = 1\nlet mut y = 2\nfor i in 0..3 { S.swap(mut x, mut y) }\nprint(\"${x} ${y}\")
        print(S.next(mut x) + S.next(mut x) * 10)\nprint(x)",
        "bytes(070700) bytes(000000)\n[3.0, 4.0] [1.5, 2.0]\n2 1\n43\n4");
    program(&format!("{}struct Box {{ size: int, inner: Size }}\nstruct Size {{ w: int, h: int }}
        fn main() needs {{ S }} {{\nlet mut b = Box {{ size: 5, inner: Size {{ w: 1, h: 2 }} }}\nlet old = b\nS.next(mut b.size)\nS.next(mut b.inner.h)\nprint(b)\nprint(old.inner.h)\nlet r = S.next(mut b.size)\nprint(r)\n}}", service(all)),
        "Box { size: 6, inner: Size { w: 1, h: 3 } }\n2\n7");
    let wrong = |body: &str, want: &str| rejects(&format!("{}fn main() needs {{ S }} {{\n{body}\n}}", service(&format!("{all}\nfn same(x: u64) -> u64"))), want);
    wrong("let mut n = 1\nS.next(n)", "write `mut n`");
    wrong("S.next(5)", "let mut n = ...");
    wrong("let n = 1\nS.next(mut n)", "let mut n");
    wrong("let mut n = 1\nS.same(mut n)", "leave out `mut`");
    wrong("let mut n = 1\nS.swap(mut n, mut n)", "can't change a variable twice");
    wrong("let mut n = [1]\nS.next(mut n[0])", "put the value into a `let mut` variable first");
    wrong("let mut n = 1.5\nS.next(mut n)", "expected `int`");
    wrong("let mut n = 1\nprint(mut n)", "only for functions from libraries");
    wrong("let mut n = 1\nS.next(&n)", "write `mut x`");
}

#[test]
fn callbacks() {
    let all = "fn visit(n: i32, f: fn(i32, f64, str) -> f64) -> f64\nfn keep(f: (fn(i32, f64, str) -> f64)?)\nfn use_kept() -> f64\nfn half(x: f32) -> f32\nfn on_thread(f: fn(i32) -> i32) -> i32";
    with(all, "let k = 10.0\nprint(S.visit(3, (i, x, name) => x * k + (i + name.len()).to_float()))
        print(S.visit(2, (i, x, name) => S.visit(2, (j, y, n) => y + S.half(1.0))))
        S.keep(some((i, x, name) => { print(\"${i} ${x} ${name}\"); x * k }))\nprint(S.use_kept())\nprint(S.use_kept())
        S.keep(none)\nprint(S.use_kept())",
        "24.0\n3.0\n7 1.0 kept\n10.0\n7 1.0 kept\n10.0\n-1.0");
    // Many function values, but only a few different ones.
    with(all, "let mut t = 0.0\nfor i in 0..20000 { let m = i % 3; t += S.visit(1, (j, x, n) => m.to_float()) }\nprint(t)", "19999.0");
    with(all, "let mut t = 0.0\nfor i in 0..1000 { t += S.visit(1, (j, x, n) => i.to_float()) }\nprint(t)", "499500.0");
    fails(all, "for i in 0..200000 { S.visit(1, (j, x, n) => i.to_float()) }", &["too many function values"]);
    fails(all, "let xs = [1.0]\nprint(\"first\")\nS.visit(3, (i, x, name) => xs[i])\nprint(\"never\")", &["index 1 is out of range"]);
    // The second `use_kept` goes directly from machine code, which has to see the error too.
    fails(all, "S.keep(none)\nS.use_kept()\nS.keep(some((i, x, name) => [1.0][i]))\nprint(S.use_kept())\nprint(\"never\")", &["index 7 is out of range"]);
    let (ok, out, err) = on("run", &format!("{}fn main() needs {{ S }} {{ print(S.on_thread(x => x + 1)) }}", service(all)));
    assert!(ok && out == "0\n" && err.contains("from a thread of its own"), "{out}{err}");
}

/// Structs can have nearly everything in them.
#[test]
fn full_structs() {
    let all = "struct S8 { x: f32, y: f32 }
        struct S4 { a: i16, b: i16 }
        struct Op { run: (fn(i32) -> i32)?, on: bool, name: wstr?, at: ref S8?, pairs: [S4; 2] }
        fn apply(op: ref Op, x: i32) -> i32\nfn turn(op: mut Op)\nfn put_twice(op: mut Op)
        fn first_of(pair: ref [S4; 2]?) -> ref S4?\nfn first(pair: ref [S4; 2]) -> S4? = \"first_of\"".replace("\nfn first(pair: ref [S4; 2]) -> S4? = \"first_of\"", "");
    with(&all, "let mut op = c_zero(Op)\nprint(S.apply(op, 1))\nprint(\"${op.run.is_none()} ${op.name} ${op.at} ${op.pairs}\")
        let k = 3\nop = Op { run: some(n => n * k), on: true, name: some(\"a\"), at: some(S8 { x: 20.0, y: 0.0 }), pairs: [S4 { a: 1, b: 2 }, S4 { a: 3, b: 4 }] }
        print(S.apply(op, 5))
        S.turn(mut op)\nprint(\"${op.on} ${op.name} ${op.at} ${op.pairs[0]}\")
        // The function came back from C.
        print(match op.run { some(f) => f(7), none => 0 })
        print([S.first_of(some(op.pairs)), S.first_of(none)])",
        "-1\ntrue none none [S4 { a: 0, b: 0 }, S4 { a: 0, b: 0 }]\n1136\nfalse some(\"a\") some(S8 { x: 20.0, y: 0.0 }) S4 { a: 2, b: 2 }\n21\n[some(S4 { a: 2, b: 2 }), none]");
    fails(&all, "let mut op = c_zero(Op)\nS.put_twice(mut op)", &["`run` in `Op`", "isn't one of Fire's; declare it as `Ptr`"]);
}

/// Calls from Fire to C and back, without an end.
#[test]
fn too_deep() {
    let code = format!("{}fn deep(n: int) -> float needs {{ S }} {{ S.visit(1, (i, x, name) => deep(n + 1)) }}\nfn main() needs {{ S }} {{ print(deep(0)) }}", service("fn visit(n: i32, f: fn(i32, f64, str) -> f64) -> f64"));
    let (ok, _, err) = on("run", &code);
    assert!(!ok && (err.contains("too many") || err.contains("calls")) && !err.contains("overflow"), "{err}");
}

#[test]
fn interactive() {
    let path = folder().join("shapes").display().to_string().replace('\\', "/");
    let input = format!("service C from \"c\" {{ fn abs(n: i32) -> i32 }}\nC.abs(-5)\nC.abs(-6)\nservice S from \"{path}\" {{ fn half(x: f32) -> f32 }}\nS.half(3.0)\n");
    let o = fire(&[], &input);
    let out = String::from_utf8_lossy(&o.stdout).to_string() + &String::from_utf8_lossy(&o.stderr);
    assert!(out.contains('5') && out.contains('6') && out.contains("1.5"), "{out}");
}

#[test]
fn layers() {
    let code = format!("{}layer Fake: S {{\nfn half(x: float) -> float {{ x }}\nfn flip(x: bool) -> bool {{ x }}\n}}
        fn both() -> str needs {{ S }} {{ \"${{S.half(3.0)}} ${{S.flip(true)}}\" }}
        test \"fake\" {{ assert provide {{ Fake }} {{ both() }} == \"3.0 true\" }}
        test \"real\" {{ assert provide {{ S }} {{ both() }} == \"1.5 false\" }}
        fn main() needs {{ S }} {{ for i in 0..2 {{ print(both()); print(provide {{ Fake }} {{ both() }}) }}; print(both()) }}",
        service("fn half(x: f32) -> f32\nfn flip(x: bool) -> bool"));
    program(&code, "1.5 false\n3.0 true\n1.5 false\n3.0 true\n1.5 false");
    let (ok, out, err) = on("test", &code);
    assert!(ok && out.contains("2 passed"), "{out}{err}");
    rejects(&format!("{}layer Fake: S {{ fn next(n: int) -> int {{ n }} }}\nfn main() {{}}", service("fn next(n: mut i32) -> i32")), "a layer can't stand for `S`");
    rejects(&format!("{}fn main() {{ S.half(1.0) }}", service("fn half(x: f32) -> f32")), "needs `S`");
}

#[test]
fn wrong_declarations() {
    no_service("fn f(n: int)", "`int` of C is `i32`");
    no_service("fn f(n: DWORD)", "write `u32`");
    no_service("fn f(n: HANDLE)", "is a `Ptr`");
    no_service("fn f(n: size_t)", "write `u64`");
    no_service("fn f(n: Own)", "declare it inside this service");
    no_service("fn f(n: i33)", "unknown type `i33`");
    no_service("fn f(n: i32?)", "only an address can be NULL");
    no_service("fn f(n: [i32; 4])", "write `ref [i32; 4]`");
    no_service("fn f() -> [i32]", "C doesn't say how long this list is");
    no_service("fn f() -> bytes", "use `Ptr`");
    no_service("struct A { b: bytes }", "write `[u8; 32]`");
    no_service("struct A { b: [i32] }", "write `[i32; 8]`");
    no_service("struct A { b: A }", "contains itself");
    no_service("struct A { b: B }\nstruct B { c: [A; 2] }", "contains itself");
    no_service("struct A { a: [f64; 9000000], b: [f64; 9000000], c: [f64; 9000000], d: [f64; 9000000] }", "is too large");
    no_service("struct A {}", "at least one field");
    no_service("fn f(n: mut str)", "give C room to write");
    no_service("fn f(n: ref bytes)", "leave out `ref`");
    no_service("fn f(n: ref ref i32)", "an address of an address is a `Ptr`");
    no_service("fn f() -> mut i32", "only works for parameters");
    no_service("fn f(g: fn(i32) -> str)", "return a `Ptr`");
    no_service("fn f(text: str, ...)", "declare it with what you pass");
    no_service("fn f(n: i32) needs { Fs }", "can't have `needs`");
    no_service("fn f<T>(n: T)", "type parameters");
    no_service("fn f(n: i32)\nfn f(n: i64)", "is already declared");
    no_service("fn f(n: [str: i32])", "C has no maps");
    // The names are looked up in the library.
    let from = |library: &str, inside: &str, want: &str| rejects(&format!("service S from \"{library}\" {{ {inside} }}\nfn main() {{}}"), want);
    from("nolib", "fn f()", "can't find the library `nolib`");
    from("some/nolib", "fn f()", "there is no file");
    if cfg!(any(windows, target_os = "linux")) {
        from("c", "fn strlem(s: str) -> u64", "did you mean `strle");
        rejects(&format!("{}fn main() {{}}", service("fn plus(x: i32) -> i32")), "write `extern \"C\"` in front of `plus`");
        rejects(&format!("{}fn main() {{}}", service("fn halve(x: f32) -> f32")), "did you mean `half`");
        let text = folder().join("text").display().to_string().replace('\\', "/");
        let file = format!("{text}{}", std::env::consts::DLL_SUFFIX);
        std::fs::write(&file, "This isn't a library. ".repeat(9)).unwrap();
        let (ok, _, err) = on("run", &format!("service S from \"{file}\" {{ fn f() }}\nfn main() needs {{ S }} {{ S.f() }}"));
        assert!(!ok && err.contains("text"), "{err}");
    }
    if cfg!(windows) {
        from("user32", "fn MessageBox(w: Ptr?) -> i32", "write `= \"MessageBoxW\"`");
    } else {
        from("kernel32", "fn GetTickCount64() -> u64", "is a library of Windows");
    }
}

/// What works on every system in the same way.
#[test]
fn library_of_c() {
    program("service C from \"c\" {
            struct Parts { whole: i32, rest: i32 }
            fn div(a: i32, b: i32) -> Parts
            fn sin(x: f64) -> f64
            fn strtol(text: str, end: mut Ptr?, base: i32) -> i32
        }
        fn main() needs { C } { print(C.div(17, 5))\nprint(C.sin(0.0))\nlet mut end = none\nprint(C.strtol(\"ff\", mut end, 16)) }",
        "Parts { whole: 3, rest: 2 }\n0.0\n255");
}

#[test]
#[cfg(target_os = "linux")]
fn on_linux() {
    // `...` in C, where the caller has to say that there are floats.
    program("service C from \"c\" { fn snprintf(to: mut bytes, room: u64, form: str, a: f64, b: i32, c: f64) -> i32 }
        import \"memory\"
        fn main() needs { C } { for i in 0..3 { let mut to = new_bytes(40)\nC.snprintf(mut to, 40, \"%.2f %d %.1f\", 1.25, i, 2.5)\nprint(text_in(to)) } }",
        "1.25 0 2.5\n1.25 1 2.5\n1.25 2 2.5");
    // The error number of the system stays as the function left it.
    program("import \"memory\"\nservice C from \"c\" { fn chdir(to: str) -> i32\nfn place() -> Ptr = \"__errno_location\" }
        fn main() needs { C, Memory } { print(C.chdir(\"/no such folder\"))\nprint(C.place().bytes_at(1)) }", "-1\nbytes(02)");
    // `\\` in a path, the file without `lib` in front, and one that needs another library.
    let place = folder().join("short");
    std::fs::create_dir_all(&place).unwrap();
    std::fs::copy(folder().join("libshapes.so"), place.join("plain.so")).unwrap();
    let file = place.join("main.fire");
    std::fs::write(folder().join("main.fire"), "service S from \"short\\\\plain\" { fn half(x: f32) -> f32 }\nfn main() needs { S } { print(S.half(3.0)) }").unwrap();
    let o = fire(&["run", folder().join("main.fire").to_str().unwrap()], "");
    assert_eq!(String::from_utf8_lossy(&o.stdout), "1.5\n", "{o:?}");
    std::fs::write(&file, "service S from \"plain\" { fn half(x: f32) -> f32 }\nfn main() needs { S } { print(S.half(5.0)) }").unwrap();
    let app = place.join("out").join("app");
    std::fs::create_dir_all(app.parent().unwrap()).unwrap();
    let o = fire(&["build", file.to_str().unwrap(), app.to_str().unwrap()], "");
    assert!(o.status.success(), "{o:?}");
    let o = Command::new(&app).current_dir("/").output().unwrap();
    assert_eq!(String::from_utf8_lossy(&o.stdout), "2.5\n", "{o:?}");
}

#[test]
#[cfg(any(windows, target_os = "linux"))]
fn crashes() {
    let all = "fn peek(at: Ptr) -> i32\nfn total(words: Ptr, n: i32) -> i32";
    for body in ["print(\"before\")\nS.peek(Ptr { address: 16 })", "let mut n = 5\nprint(\"before\")\nS.total(Ptr { address: 16 }, 1)"] {
        let (ok, out, err) = on("run", &format!("{}fn main() needs {{ S }} {{\n{body}\n}}", service(all)));
        assert!(!ok && out == "before\n", "{out}{err}");
        assert!(err.contains("crashed: it tried to read memory right after NULL (at 16)") && err.contains("how many parameters"), "{err}");
    }
    // The second call goes directly from machine code.
    fails("fn same(x: u64) -> u64\nfn peek(at: u64) -> i32", "S.same(1)\nlet f = (a: int) => S.peek(a)\nprovide { S } { S.same(2) }\nf(-1)", &["`peek`", "crashed: it tried to read memory"]);
    fails("fn visit(n: i32, f: Ptr) -> f64", "S.visit(1, Ptr { address: 0 })", &["crashed: it tried to run memory at NULL"]);
    fails("fn poke(at: Ptr)", "S.poke(Ptr { address: 24 })", &["crashed: it tried to write memory right after NULL (at 24)"]);
    fails("fn dive(n: i32) -> i32", "S.dive(1)", &["crashed: it used up the stack", "calls itself without an end"]);
    if cfg!(target_arch = "x86_64") {
        fails("fn divide(a: i32, b: i32) -> i32", "print(S.divide(7, 2))\nS.divide(1, 0)", &["crashed: it divided by zero"]);
        // The size of the code around it changes where the functions start.
        for n in 0..12 {
            let more = "print(S.divide(7, 2))\n".repeat(n);
            fails("fn divide(a: i32, b: i32) -> i32", &format!("{more}S.divide(1, 0)"), &["crashed: it divided by zero"]);
        }
    }
    if cfg!(target_os = "linux") {
        fails("fn give_up()", "S.give_up()", &["`give_up` of the library", "crashed: it gave up"]);
    }
}

#[test]
fn memory_library() {
    program(&format!("import \"memory\"\n{}fn main() needs {{ S, Memory }} {{
        let p = allocate(16)\np.put_bytes(\"hello\".to_bytes())\nprint(p.bytes_at(7))\nprint(p.text_at())\nprint(p.moved(1).text_at())\np.release()
        print(S.wide_name().wide_text_at())\nprint(S.name_of(1).text_at())\nprint(wide_text_in([0x41, 0x1f525 >> 10, 0, 5]).len())
        print(text_in(\"ab\\0cd\".to_bytes()))\nprint(text_in(\"ab\".to_bytes()))\nprint(null().is_null())\n}}", service("fn wide_name() -> Ptr\nfn name_of(i: i32) -> Ptr")),
        "bytes(68656c6c6f0000)\nhello\nello\nfün\none\n2\nab\nab\ntrue");
}

#[test]
fn python_library() {
    let start = "import \"python\"\nstruct Two { a: int, b: str }\n";
    let (ok, _, err) = on("check", &format!("{start}fn main() {{}}"));
    if !ok && err.contains("can't find Python") {
        eprintln!("skipped, because there is no Python here");
        return;
    }
    program(&format!("{start}fn work() -> Result<(), str> needs {{ Python }} {{
        py_run(\"import math\\ndef twice(x): return x * 2\\nprint('from Python')\")?
        let n: int = py_eval(\"twice(21)\")?\nprint(n)
        let t: str = py_eval_with(\"b * a\", Two {{ a: 2, b: \"é\\\"'\" }})?\nprint(t)
        py_set(\"xs\", [3, 1])?\nlet xs: [int] = py_eval(\"sorted(xs)\")?\nprint(xs)
        let bad: Result<int, str> = py_eval(\"1 / 0\")\nprint(bad)
        print(py_run(\"a = 1\\nb = nothing\"))\nlet odd: Result<int, str> = py_eval(\"'text'\")\nprint(match odd {{ .Ok(_) => \"?\", .Err(_) => \"no int\" }})
        .Ok(())\n}}\nfn main() needs {{ Python }} {{ print(work()) }}"),
        "from Python\n42\né\"'é\"'\n[1, 3]\nResult.Err(\"ZeroDivisionError: division by zero\")\nResult.Err(\"NameError: name 'nothing' is not defined (line 2)\")\nno int\nResult.Ok(())");
}

#[test]
fn apps_take_their_libraries() {
    let place = folder().join("app");
    let source = folder().join("fractal.fire");
    std::fs::copy("examples/native/fractal.fire", &source).unwrap();
    let app = place.join(format!("draw{}", std::env::consts::EXE_SUFFIX));
    std::fs::create_dir_all(&place).unwrap();
    let o = fire(&["build", source.to_str().unwrap(), app.to_str().unwrap()], "");
    assert!(o.status.success() && String::from_utf8_lossy(&o.stdout).contains("next to it"), "{o:?}");
    let picture = fire(&["run", source.to_str().unwrap()], "").stdout;
    let o = Command::new(&app).current_dir("/").output().unwrap();
    assert!(o.status.success() && o.stdout == picture && picture.len() > 2000, "{o:?}");
}
