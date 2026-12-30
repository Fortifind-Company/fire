//! Low-level work: bits, raw bytes, encryption, files, other programs and connections.

mod common;

use common::*;
use std::io::{Read, Write};
use std::net::TcpListener;

#[test]
fn bits() {
    prints("print(0xff & 0b1010 | 1 << 4 ^ 3)\nprint(-8 >> 1)\nprint(-8 >>> 60)\nprint(~5)", "27\n-4\n15\n-6");
    prints(
        "let mut x = 5\nx <<= 3\nx |= 1\nx ^= 0xf\nx &= ~2\nx >>= 1\nx >>>= 1\nprint(x)\nlet xs = [1]\nlet mut ys = xs\nys[0] <<= 4\nprint(ys)",
        "9\n[16]",
    );
    // Shifts bind tighter than `&`, and that tighter than comparisons.
    prints("print(1 + 1 << 2)\nprint(6 & 3 == 2)\nprint(1 < 2 && 5 > 3)\nprint(8 >> 1 > 3)", "8\ntrue\ntrue\ntrue");
    prints("print(0xffff_ffff_ffff_ffff)\nprint((255).hex())\nprint((-1).hex())\nprint((0xff).count_ones())", "-1\nff\nffffffffffffffff\n8");
    prints(
        "let max = 9223372036854775807\nprint(max.wrap_add(1))\nprint(max.wrap_mul(3))\nprint((-max).wrap_sub(5))",
        "-9223372036854775808\n9223372036854775805\n9223372036854775804",
    );
    // Types can still end with several `>`.
    program(
        "struct Box<T> { v: T }\nfn f(x: Box<Box<Box<int>>>) -> int { x.v.v.v >> 1 }\nfn main() { print(f(Box { v: Box { v: Box { v: 9 } } })) }",
        "4",
    );
    stops("print(1 << 64)", "bits can be moved by 0 to 63 places, not 64");
    stops("let n = -1\nprint(1 >> n)", "bits can be moved by 0 to 63 places, not -1");
    rejects("fn main() { print(true & false) }", "for `bool` write `&&`, `||` and `!=`");
    rejects("fn main() { print(1.5 | 2.0) }", "bits are only in `int`");
    rejects("fn main() { print(0b12) }", "write bytes like `0xff` and bits like `0b1010`");
    rejects("fn main() { print(0x1ffffffffffffffff) }", "this isn't a number of up to 64 bits");
}

#[test]
fn raw_bytes() {
    prints(
        "let mut b = new_bytes(3)\nb[0] = 255\nb[1] += 7\nb[1] <<= 2\nb.push(9)\nlet old = b\nb[2] = 1\nprint(b)\nprint(old)\nprint(b.len())\nprint(b == old)",
        "bytes(ff1c0109)\nbytes(ff1c0009)\n4\nfalse",
    );
    prints("for i, x in \"né\".to_bytes() { print(\"${i} ${x}\") }\nfor x in [7, 8].to_bytes() { print(x) }", "0 110\n1 195\n2 169\n7\n8");
    prints(
        "let b = \"héllo\".to_bytes()\nprint(b.to_str())\nprint(b.slice(0, 2).to_str())\nprint(b.hex())\nprint(b.base64())\nprint(b.find(\"l\".to_bytes()))\nprint(b.find(new_bytes(9)))",
        "some(\"héllo\")\nnone\n68c3a96c6c6f\naMOpbGxv\nsome(3)\nnone",
    );
    prints("print(\"FF0a\".from_hex())\nprint(\"abc\".from_hex())\nprint(\"né\".from_hex())\nprint(\"!\".from_base64())", "some(bytes(ff0a))\nnone\nnone\nnone");
    prints("let m = [\"b\".to_bytes(): 2, \"a\".to_bytes(): 1]\nprint(m[\"a\".to_bytes()])\nprint(m)", "1\n[bytes(61): 1, bytes(62): 2]");
    // Deep inside other values, with a copy that must stay as it was.
    program(
        "struct Page { data: bytes, xs: [floats] }\nfn main() {\nlet mut p = Page { data: new_bytes(2), xs: [new_floats(2)] }\nlet q = p\np.data[1] = 3\np.xs[0][1] -= 1.5\np.xs[0].push(2.0)\nprint(p)\nprint(q)\n}",
        "Page { data: bytes(0003), xs: [floats([0.0, -1.5, 2.0])] }\nPage { data: bytes(0000), xs: [floats([0.0, 0.0])] }",
    );
    prints(
        "let f = [1.5, 2.0].to_floats()\nlet mut s = 0.0\nfor x in f { s += x }\nprint(s)\nprint((f + f).to_list())\nprint(f.slice(1, 2))\nprint(to_json(f))",
        "3.5\n[1.5, 2.0, 1.5, 2.0]\nfloats([2.0])\n[1.5,2]",
    );
    prints(
        "let f: Result<floats, str> = from_json(\"[1,2.5]\")\nprint(f)\nlet b: Result<bytes, str> = from_json(to_json(\"hi\".to_bytes()))\nprint(b)\nlet x: Result<floats, str> = from_json(\"[1,true]\")\nprint(x)\nlet y: Result<bytes, str> = from_json(\"\\\"!\\\"\")\nprint(y)",
        "Result.Ok(floats([1.0, 2.5]))\nResult.Ok(bytes(6869))\nResult.Err(\"expected a number, found a bool at `[1]`\")\nResult.Err(\"expected Base64\")",
    );
    for (body, want) in [
        ("b[0] = 256", "a byte is a number from 0 to 255, not 256"),
        ("b[0] -= 1", "a byte is a number from 0 to 255, not -1"),
        ("b.push(300)", "a byte is a number from 0 to 255, not 300"),
        ("b[2] = 0", "index 2 is out of range: the list has 2 items"),
        ("print(b[-1])", "index -1 is out of range: the list has 2 items"),
        ("print(b.slice(1, 3))", "can't take 1 to 3 of a list with length 2"),
        ("b = [1, 256].to_bytes()", "a byte is a number from 0 to 255, not 256"),
        ("b = new_bytes(-1)", "can't make a list with -1 zeros"),
    ] {
        stops(&format!("let mut b = new_bytes(2)\n{body}"), want);
    }
    rejects("fn main() { let b: bytes = \"text\" }", "write `text.to_bytes()`");
    rejects("fn main() { let b = new_bytes(2)\nb[0] = 1 }", "declare it with `let mut b`");
    rejects("fn main() { print(new_bytes(1) + \"x\") }", "turn the text into bytes with `.to_bytes()`");
    rejects("fn main() { print([1].to_floats()) }", "xs.map(x => x.to_float())");
    let (ok, out, err) = on(
        "test",
        "test \"back and forth\" (b: bytes, f: floats) {\nassert b.hex().from_hex() == some(b)\nassert b.base64().from_base64() == some(b)\nassert b.to_list().to_bytes() == b\nassert f.to_list().to_floats() == f\n}\ntest \"simple\" (b: bytes) { assert b.len() < 3 }",
    );
    assert!(!ok && out.contains("ok      back and forth") && out.contains("with b = bytes(000000)"), "{out}{err}");
}

/// Compared with the values in the standards, not with what Fire says itself.
#[test]
fn security() {
    let tests = r#"import "crypto"
fn raw(s: str) -> bytes { s.from_hex() ?? panic("not hex") }
test "hashes" {
    let abc = "abc".to_bytes()
    assert sha256(abc).hex() == "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    assert sha512(abc).hex().starts_with("ddaf35a193617abacc417349ae204131")
    assert sha1(abc).hex() == "a9993e364706816aba3e25717850c26c9cd0d89d"
    assert md5(abc).hex() == "900150983cd24fb0d6963f7d28e17f72"
}
test "hmac, RFC 4231 case 2" {
    let mac = hmac_sha256("Jefe".to_bytes(), "what do ya want for nothing?".to_bytes())
    assert mac.hex() == "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
}
test "ed25519, RFC 8032 test 3" {
    let key = raw("c5aa8df43f9f837bedb7442f31dcb7b166d38535076f094b85ce3a2e0b4458f7")
    let public = public_key(key)
    assert public.hex() == "fc51cd8e6218a1a38da47ed00230f0580816ed13ba3303ac5deb911548908025"
    let signature = sign(raw("af82"), key)
    assert signature.hex() == "6291d657deec24024827e69c3abe01a30ce548a284743a445e3680d7db5ac3ac18ff9b538d16f290ae67f760984dc6594a7c15e9716ed28dc027beceea1ec40a"
    assert is_signed(raw("af82"), signature, public)
    assert !is_signed(raw("af83"), signature, public)
    assert !is_signed(raw("af82"), new_bytes(3), public)
    assert !is_signed(raw("af82"), signature, new_bytes(5))
}
test "passwords" {
    // From the tests of the reference program for argon2.
    assert check_password("password", "\$argon2id\$v=19\$m=65536,t=2,p=1\$c29tZXNhbHQ\$CTFhFdXPJO1aFaMaO6Mm5c8y7cJHAph8ArZWb2GRPPc")
    provide { SeededRandom(1) } {
        let hash = hash_password("hunter2")
        assert hash.starts_with("\$argon2id\$v=19\$m=19456,t=2,p=1\$")
        assert check_password("hunter2", hash) && !check_password("hunter3", hash)
        assert hash != hash_password("hunter2")
    }
    assert !check_password("hunter2", "") && !check_password("", "hunter2")
}
test "encryption" {
    provide { SeededRandom(1) } {
        let key = new_key()
        let secret = encrypt("hello".to_bytes(), key)
        assert secret != encrypt("hello".to_bytes(), key) && secret.len() == 24 + 5 + 16
        assert decrypt(secret, key) == some("hello".to_bytes())
        for i in 0..secret.len() {
            let mut changed = secret
            changed[i] ^= 1
            assert decrypt(changed, key) == none
        }
        assert decrypt(secret, new_key()) == none && decrypt(new_bytes(10), key) == none
        let locked = lock("hello".to_bytes(), "open")
        assert unlock(locked, "open") == some("hello".to_bytes())
        assert unlock(locked, "Open") == none && unlock(new_bytes(3), "open") == none
    }
}
test "comparing" {
    assert same("ab".to_bytes(), "ab".to_bytes()) && !same("ab".to_bytes(), "ac".to_bytes())
    assert !same("ab".to_bytes(), "abc".to_bytes()) && same(new_bytes(0), new_bytes(0))
}"#;
    let (ok, out, err) = on("test", tests);
    assert!(ok && out.contains("6 passed, 0 failed"), "{out}{err}");
    // Real random numbers differ and cover their range.
    program(
        "import \"crypto\"\nfn main() needs { Random } {\nassert new_key() != new_key()\nassert new_token().len() == 48\nlet mut seen = new_bytes(256)\nfor b in random_bytes(20000) { seen[b] = 1 }\nassert !seen.to_list().contains(0)\nlet mut low = 0\nfor i in 0..10000 { if Random.int(1, 10) <= 5 { low += 1 } }\nassert low > 4600 && low < 5400\nprint(\"fine\")\n}",
        "fine",
    );
    let main = |body: &str| format!("import \"crypto\"\nfn main() needs {{ Random }} {{ {body} }}");
    let (ok, _, err) = on("run", &main("print(encrypt(new_bytes(1), new_bytes(5)))"));
    assert!(!ok && err.contains("the key must have 32 bytes, not 5"), "{err}");
    let (ok, _, err) = on("run", &main("print(key_from_password(\"a\", new_bytes(2)))"));
    assert!(!ok && err.contains("the salt needs at least 8 bytes"), "{err}");
    // What the library is built on stays inside it, and its names are free for programs.
    rejects("fn main() { print(native_hash(\"md5\", new_bytes(1))) }", "unknown function `native_hash`");
    program("import \"crypto\"\nfn sha256(x: int) -> int { x + 1 }\nfn main() { print(sha256(1)) }", "2");
}

const FILES: &str = r#"fn tour(dir: str) -> [str] needs { Fs } {
    let mut out: [str] = []
    let short = (paths: [str]) => paths.map(p => p.slice(dir.len(), p.len())).join(" ")
    out.push("${Fs.make_folder("${dir}/a/b")} ${Fs.write_text("${dir}/a/one.txt", "one")} ${Fs.append_text("${dir}/a/one.txt", " two")}")
    out.push("${Fs.read_text("${dir}/a/one.txt")} ${Fs.write_bytes("${dir}/a/b/raw", [0, 255].to_bytes())}")
    out.push("${Fs.read_text("${dir}/a/b/raw")} ${Fs.read_bytes("${dir}/a/b/raw")}")
    out.push("${Fs.list("${dir}/a")} ${Fs.list("${dir}/nope")} ${Fs.list("${dir}/a/one.txt")} ${short(all_files(dir))}")
    out.push("${Fs.info("${dir}/a/one.txt").map(i => i.size)} ${Fs.info("${dir}/a").map(i => i.is_folder)} ${Fs.info("${dir}/x").is_none()}")
    out.push("${Fs.copy("${dir}/a/one.txt", "${dir}/a/copy.txt")} ${Fs.copy("${dir}/a/one.txt", "${dir}/a/copy.txt")}")
    out.push("${Fs.move("${dir}/a/copy.txt", "${dir}/a/one.txt")} ${Fs.move("${dir}/a/copy.txt", "${dir}/moved.txt")}")
    out.push("${Fs.move("${dir}/a", "${dir}/z")} ${Fs.move("${dir}/none", "${dir}/y")} ${short(all_files(dir))}")
    out.push("${Fs.remove("${dir}/z")} ${all_files(dir).all(p => Fs.remove(p))} ${Fs.write_text(dir, "x")}")
    out.push("${Fs.remove("${dir}/z")} ${Fs.remove("${dir}/z/b")} ${Fs.remove("${dir}/z")} ${Fs.remove("${dir}/z")} ${Fs.list(dir)}")
    out
}
fn main() needs { Fs, Env } {
    let real = tour(Env.args()[0])
    for line in real { print(line) }
    provide { MemFs } { assert Fs.make_folder("d") && tour("d") == real }
}"#;

#[test]
fn files_and_folders() {
    let dir = folder("files");
    let main = dir.join("main.fire");
    std::fs::write(&main, FILES).unwrap();
    let place = dir.join("place");
    std::fs::create_dir(&place).unwrap();
    let place = place.to_str().unwrap().replace('\\', "/");
    let o = fire(&["run", main.to_str().unwrap(), &place], "");
    let want = "true true true\nsome(\"one two\") true\nnone some(bytes(00ff))\nsome([\"b\", \"one.txt\"]) none none /a/b/raw /a/one.txt\nsome(7) some(true) true\ntrue false\nfalse true\ntrue false /moved.txt /z/b/raw /z/one.txt\nfalse true false\nfalse true true false some([])\n";
    assert_eq!(String::from_utf8_lossy(&o.stdout), want, "{}", String::from_utf8_lossy(&o.stderr));
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn other_programs() {
    // Fire itself is a program that is there on every computer with these tests.
    let dir = folder("programs");
    let fire_path = env!("CARGO_BIN_EXE_fire").replace('\\', "/");
    std::fs::write(dir.join("echo.fire"), "fn main() needs { Console, Env } {\nfor i in 0..Env.args().len() { print(Env.args()[i]) }\nlet mut n = 0\nfor i in 0..1000000 { match Console.read_line() { some(l) => n += l.len(), none => return print(n) } }\n}").unwrap();
    std::fs::write(dir.join("fail.fire"), "fn main() { print(\"so far\")\npanic(\"oops\") }").unwrap();
    let code = format!(
        r#"fn main() needs {{ Process, Fs }} {{
    let fire = "{fire_path}"
    let dir = "{}"
    print(Process.run_in(dir, fire, ["run", "echo.fire", "a b", "\"q\"", "%PATH%"], "x\n".repeat(200000)))
    match Process.run_in(dir, fire, ["run", "fail.fire"], "") {{
        .Ok(o) => print("${{o.code}} ${{o.out.trim()}} ${{o.err.contains("oops")}}")
        .Err(e) => print(e)
    }}
    print(Process.run("no-such-program", []))
    print(Process.run_in("no/such/folder", fire, [], ""))
}}"#,
        dir.to_str().unwrap().replace('\\', "/")
    );
    let (ok, out, err) = on("run", &code);
    let missing = format!("Result.Err(\"can't run {fire_path}: there's no folder no/such/folder\")");
    let want = [
        r#"Result.Ok(Output { code: 0, out: "a b\n\"q\"\n%PATH%\n200000\n", err: "" })"#,
        "1 so far true",
        r#"Result.Err("can't run no-such-program: there's no such program")"#,
        &missing,
    ];
    assert!(ok, "{err}");
    assert_eq!(out.lines().collect::<Vec<_>>(), want);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn connections() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    // Greets, sends back what comes in large letters, and leaves.
    let server = std::thread::spawn(move || {
        let (mut s, _) = listener.accept().unwrap();
        s.write_all(b"hi").unwrap();
        let mut b = [0; 5];
        s.read_exact(&mut b).unwrap();
        s.write_all(&b.to_ascii_uppercase()).unwrap();
    });
    let code = format!(
        r#"fn talk() -> Result<str, str> needs {{ Net }} {{
    let c = Net.connect("127.0.0.1", {port}, 2000)?
    let mut said = Net.receive(c, 100, 2000)?
    print(Net.receive(c, 100, 50))
    Net.send(c, "hello".to_bytes())?
    for i in 0..10 {{
        let more = Net.receive(c, 2, 2000)?
        if more.len() == 0 {{ break }}
        said += more
    }}
    Net.close(c)
    print(Net.send(c, new_bytes(1)))
    .Ok(said.to_str() ?? "")
}}
fn main() needs {{ Net }} {{
    print(talk())
    print(Net.connect("no-such-host.invalid", 80, 500))
    print(Net.connect("127.0.0.1", 0, 500))
    match Net.lookup("localhost") {{ .Ok(all) => print(all.contains("127.0.0.1") || all.contains("::1")), .Err(e) => print(e) }}
}}"#
    );
    program(
        &code,
        "Result.Err(\"no answer in time\")\nResult.Err(\"this connection is closed\")\nResult.Ok(\"hiHELLO\")\nResult.Err(\"can't connect to no-such-host.invalid:80: there's no such name\")\nResult.Err(\"can't connect to 127.0.0.1:0: a port is a number from 1 to 65535\")\ntrue",
    );
    server.join().unwrap();
}

#[test]
fn layers_for_tests() {
    let (ok, out, err) = on(
        "test",
        r#"test "programs and computers" {
    provide { FakeProcess(["git status": "clean"]), FakeNet(["home:22": "SSH-2.0"]) } {
        match Process.run("git", ["status"]) { .Ok(o) => { assert o.out == "clean" && o.code == 0 }, .Err(_) => { assert false } }
        match Process.run("git", ["push"]) { .Ok(_) => { assert false }, .Err(e) => { assert e.contains("no such program") } }
        match Net.connect("home", 22, 10) {
            .Ok(c) => {
                match Net.receive(c, 3, 10) { .Ok(b) => { assert b.to_str() == some("SSH") }, .Err(_) => { assert false } }
                match Net.receive(c, 99, 10) { .Ok(b) => { assert b.to_str() == some("-2.0") }, .Err(_) => { assert false } }
                match Net.receive(c, 99, 10) { .Ok(b) => { assert b.len() == 0 }, .Err(_) => { assert false } }
            }
            .Err(_) => { assert false }
        }
        match Net.connect("home", 23, 10) { .Ok(_) => { assert false }, .Err(e) => { assert e.contains("nothing listens there") } }
    }
}"#,
    );
    assert!(ok && out.contains("1 passed"), "{out}{err}");
}

#[test]
fn all_processor_cores() {
    // The same results as `map`, in the same order, whatever the items and results are.
    program(
        r#"struct P { name: str, xs: [int], m: [str: float] }
enum Tree { Leaf, Node(Tree, int, Tree) }
fn tree(n: int) -> Tree { if n == 0 { .Leaf } else { .Node(tree(n - 1), n, .Leaf) } }
fn make(i: int) -> P { P { name: "n${i}", xs: range(0, i % 5), m: ["a": i.to_float(), "b": 1.5] } }
fn main() {
    let ns = range(0, 500)
    let start = 1000
    let label = "x"
    let add = (x: int) => x + start
    assert ns.parallel_map(make) == ns.map(make)
    assert ns.parallel_map(i => "${label}${add(i)}") == ns.map(i => "${label}${add(i)}")
    assert ns.map(make).parallel_map(p => p.name + p.xs.map(x => str(x)).join("")) == ns.map(i => make(i).name + range(0, i % 5).map(x => str(x)).join(""))
    assert range(0, 20).parallel_map(i => tree(500 + i)) == range(0, 20).map(i => tree(500 + i))
    assert ns.parallel_map(i => if i % 2 == 0 { some([i % 256].to_bytes().slice(0, 0)) } else { none }).len() == 500
    let fs = [(x: int) => x + 1, (x: int) => x * start]
    print(fs.parallel_map(f => f(5)))
    print(range(0, 3).parallel_map(i => range(0, 3).parallel_map(j => i * j)))
    let nothing: [int] = []
    print(nothing.parallel_map(x => x + 1))
    let shared = "same".to_bytes()
    print(range(0, 40).parallel_map(i => shared).all(b => b == shared))
}"#,
        "[6, 5000]\n[[0, 0, 0], [0, 1, 2], [0, 2, 4]]\n[]\ntrue",
    );
    // Functions that read any type from JSON, made somewhere else.
    program(
        "fn reader<T: Json>(like: T) -> fn(str) -> Result<T, str> {\n(s: str) => {\nlet r: Result<T, str> = from_json(s)\nr\n}\n}\nfn main() {\nlet read = reader([1])\nlet texts = range(0, 20000).map(i => \"[${i}]\")\nprint(texts.parallel_map(s => read(s)) == texts.map(s => read(s)))\nprint(texts.map(s => read).parallel_map(f => f(\"[5]\")).all(r => r == .Ok([5])))\n}",
        "true\ntrue",
    );
    // Text comes out in order, and only up to the first item that fails.
    let (_, out, err) = on("run", "fn main() {\nrange(0, 100).parallel_map(x => {\nprint(x)\n10 / (x - 40)\n})\n}");
    let text: Vec<String> = (0..=40).map(|i| i.to_string()).collect();
    assert_eq!(out.lines().collect::<Vec<_>>(), text);
    assert!(err.contains("division by zero") && err.contains("in `function value`, called at"), "{err}");
    stops("range(0, 50).parallel_map(x => { if x > 7 { panic(\"at ${x}\") }\nx })", "at 8");
    stops("print(range(0, 3).parallel_map(x => (y: int) => x + y).len())", "the results of `parallel_map` can't contain functions");
    // Other cores have no services, except the ones that the function makes itself.
    rejects(
        "fn main() needs { Fs } { print([\"a\"].parallel_map(p => Fs.read_text(p))) }",
        "this function uses `Fs`, but other processor cores can't use services",
    );
    let (ok, _, err) = on("run", "fn main() needs { Clock } {\nlet f = (x: int) => x + Clock.now_ms()\nprint([1, 2].parallel_map(x => f(x)))\n}");
    assert!(!ok && err.contains("a function here uses `Clock`"), "{err}");
    prints("print([\"a\", \"b\"].parallel_map(p => provide { MemFs } {\nFs.write_text(p, p)\nFs.read_text(p)\n}))", "[some(\"a\"), some(\"b\")]");
}

#[test]
fn small_functions() {
    // The code of small functions is put in the place of a call. Nothing else may change.
    program(
        r#"fn half(a: int, b: int) -> int { a / b }
fn two(a: int) -> int {
    let mut x = half(a, a - 3)
    x += 1
    x
}
fn even(n: int) -> bool { if n == 0 { true } else { odd(n - 1) } }
fn odd(n: int) -> bool { if n == 0 { false } else { even(n - 1) } }
fn root(x: float, up: bool) -> float { if up && x > 1.0 { x.sqrt() } else { -x } }
fn pair(a: int, b: int) -> int { a * 10 + b }
fn main() {
    let mut a = 1
    let b = 2
    a = pair(a, pair(b, a))
    print("${a} ${two(5)} ${even(9)} ${odd(9)} ${root(9.0, true)} ${root(9.0, false)}")
    print(range(0, 5).map(x => two(x + 4)))
}"#,
        "31 3 false true 3.0 -9.0\n[5, 3, 3, 2, 2]",
    );
    let (_, _, err) = on("run", "fn half(a: int, b: int) -> int { a / b }\nfn two(a: int) -> int { half(a, a - 3) + 1 }\nfn main() { print(two(3)) }");
    let (half, two) = (err.find("in `half`, called at"), err.find("in `two`, called at"));
    assert!(err.contains("division by zero") && half.is_some() && half < two, "{err}");
    let (_, _, err) = on("run", "fn a(n: int) -> int { b(n) + 1 }\nfn b(n: int) -> int { a(n) + 1 }\nfn main() { print(a(1)) }");
    assert!(err.contains("too much recursion"));
}
