//! JSON, websites, AI models and standalone apps.

mod common;

use common::*;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::process::{Command, Stdio};

const USER: &str = "struct User { name: str, age: int, email: str?, tags: [str], in_: bool }
enum Shape { Dot, Circle(float), Box(float, float) }
fn read(text: str) -> str {
    let user: Result<User, str> = from_json(text)
    match user { .Ok(u) => str(u), .Err(why) => why }
}
";

#[test]
fn json_values() {
    let main = r#"fn main() {
    let u = User { name: "A\"\n\\", age: 3, email: none, tags: ["é火"], in_: true }
    print(to_json(u))
    print(read(to_json(u)) == str(u))
    print(read("{\"name\": \"B\", \"age\": 3.0, \"email\": \"x\", \"tags\": [], \"in\": false, \"more\": [1, {}]}"))
    print(to_json([Shape.Dot, .Circle(1.5), .Box(1.0, 2.0)]))
    let shapes: Result<[Shape], str> = from_json("[\"Dot\", {\"Circle\": 2}, {\"Box\": [1, 2.5]}]")
    print(shapes)
    let any: Result<Json, str> = from_json("{\"a\": [1, null, true, \"\\u00e9\\ud83d\\ude00\"]}")
    print(any)
    let map: Result<[int: float], str> = from_json("{\"10\": 2, \"9\": 0.5}")
    print(map)
    print(to_json(9223372036854775807))
}"#;
    program(
        &format!("{USER}{main}"),
        r#"{"name":"A\"\n\\","age":3,"tags":["é火"],"in":true}
true
User { name: "B", age: 3, email: some("x"), tags: [], in_: false }
["Dot",{"Circle":1.5},{"Box":[1,2]}]
Result.Ok([Shape.Dot, Shape.Circle(2.0), Shape.Box(1.0, 2.5)])
Result.Ok(Json.Map(["a": Json.List([Json.Num(1.0), Json.Null, Json.Bool(true), Json.Str("é😀")])]))
Result.Ok([9: 0.5, 10: 2.0])
9223372036854775807"#,
    );
}

#[test]
fn json_mistakes() {
    let why = |json: &str, want: &str| {
        let text = json.replace('"', "\\\"");
        program(&format!("{USER}fn main() {{ print(read(\"{text}\")) }}"), want);
    };
    why(r#"{"name": "B", "tags": [], "in": false}"#, "`age` is missing");
    why(r#"{"name": "B", "age": "3"}"#, "expected a whole number, found a text at `age`");
    why(r#"{"name": "B", "age": 3.5}"#, "3.5 isn't an `int` at `age`");
    why(r#"{"name": "B", "age": 1, "tags": ["a", 1]}"#, "expected a text, found a number at `tags[1]`");
    why("{\"name\": \"B\",\n \"age\" 3}", "not valid JSON: expected `:`, found `3` at line 2, column 8");
    why("", "not valid JSON: expected a value, found the end at line 1, column 1");
    why("{} x", "not valid JSON: expected the end, found `x` at line 1, column 4");
    why(&"[".repeat(100_000), "this JSON is nested too deeply");
    rejects("fn main() { let x = from_json(\"1\")\n print(x) }", "can't tell which type to read here");
    rejects("fn f<T>(x: str) -> Result<T, str> { from_json(x) }\nfn main() {}", "can't read a type parameter");
    rejects("fn main() { print(to_json([true: 1])) }", "must be `str` or `int`");
    rejects("fn main() { print(to_json(x => 1)) }", "a function can't be turned into JSON");
    stops("print(to_json(1.0 / 0.0))", "JSON has no way to write inf");
}

#[test]
fn own_names_come_before_built_in_ones() {
    program(
        "struct Request { a: int }\nenum Json { A }\nservice Http { fn get() -> int }\nfn path(x: int) -> int { x + 1 }
layer Fixed: Http { fn get() -> int { 4 } }
fn main() { print(Request { a: 1 })\nprint(Json.A)\nprint(path(1))\nprovide { Fixed } { print(Http.get()) } }",
        "Request { a: 1 }\nJson.A\n2\n4",
    );
    rejects("enum Result { A }\nfn main() {}", "`Result` is a built-in type");
    rejects("fn main() { print(ask_claude) }", "unknown name `ask_claude`");
}

const SERVER: &str = r#"
service Count { fn next() -> int }
layer Counter: Count {
    let mut count = 0
    fn next() -> int { count += 1
        count }
}
fn handle(request: Request) -> Response needs { Count } {
    match "${request.method} ${request.path()}" {
        "GET /hello" => html_reply(200, "<b>${html_escape(request.query().get("name") ?? "you")}</b>")
        "GET /count" => json_reply(200, [Count.next()])
        "GET /crash" => text_reply(200, str([1][Count.next() + 5]))
        "GET /inject" => Response { status: 200, headers: ["x-a": request.query().get("v") ?? ""], body: "" }
        "POST /echo" => text_reply(201, "${request.headers.get("x-two") ?? "-"} ${request.body}")
        _ => text_reply(404, "not found")
    }
}
fn main() needs { Server, Env } {
    print("ready")
    provide { Counter } { print(Server.listen(Env.args()[0], handle)) }
}"#;

#[test]
fn web_server() {
    let dir = folder("server");
    let (_running, port) = start_server(&dir, SERVER);
    let get = |path: &str| talk(port, format!("GET {path} HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n").as_bytes());
    let has = |answer: String, parts: &[&str]| {
        for part in parts {
            assert!(answer.contains(part), "wanted {part}\n{answer}");
        }
    };
    has(get("/hello?name=%3Ci%3E+x"), &["HTTP/1.1 200 OK", "text/html; charset=utf-8", "\r\n\r\n<b>&lt;i&gt; x</b>"]);
    has(get("/count"), &["application/json", "[1]"]);
    has(get("/count"), &["[2]"]);
    has(get("/nope"), &["HTTP/1.1 404 Not Found"]);
    // A mistake in the program answers with 500, and the server goes on.
    has(get("/crash"), &["HTTP/1.1 500", "something went wrong"]);
    has(get("/count"), &["[4]"]);
    let answer = get("/inject?v=a%0d%0aset-cookie:x");
    assert!(answer.contains("HTTP/1.1 500") && !answer.contains("set-cookie"), "{answer}");

    let post = |headers: &str, body: &str| {
        talk(port, format!("POST /echo HTTP/1.1\r\nHost: x\r\nConnection: close\r\n{headers}\r\n{body}").as_bytes())
    };
    has(post("Content-Length: 3\r\nX-Two: 1\r\nx-two: 2\r\n", "é!"), &["201 Created", "1, 2 é!"]);
    has(post("Transfer-Encoding: chunked\r\n", "3\r\nabc\r\n2;x=1\r\nde\r\n0\r\n\r\n"), &["- abcde"]);
    has(post("Content-Length: 1\r\nContent-Length: 2\r\n", "ab"), &["400 Bad Request"]);
    has(post("Content-Length: 1\r\nTransfer-Encoding: chunked\r\n", "0\r\n\r\n"), &["400 Bad Request"]);
    has(post("Content-Length: +1\r\n", "a"), &["400 Bad Request"]);
    has(post("Content-Length: 99999999999\r\n", ""), &["413 Content Too Large"]);
    has(post("X : y\r\n", ""), &["400 Bad Request"]);
    has(talk(port, b"nonsense\r\n\r\n"), &["400 Bad Request"]);
    has(talk(port, format!("GET / HTTP/1.1\r\nA: {}\r\n\r\n", "a".repeat(70_000)).as_bytes()), &["431"]);

    let head = talk(port, b"HEAD /hello HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n");
    assert!(head.contains("200 OK") && head.contains("content-length: 10") && head.ends_with("\r\n\r\n"), "{head}");
    let two = talk(port, b"GET /count HTTP/1.1\r\nHost: x\r\n\r\nGET /count HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n");
    has(two, &["[5]", "[6]"]);

    // The other end: `Http` asks this server.
    let code = format!(
        "fn main() needs {{ Http }} {{
    print(Http.get(\"http://127.0.0.1:{port}/hello\"))
    print(Http.get(\"http://127.0.0.1:{port}/nope?key=secret\"))
    let answer = Http.send(Request {{ method: \"POST\", url: \"http://127.0.0.1:{port}/echo\", headers: [\"x-two\": \"z\"], body: \"é\" }})
    match answer {{ .Ok(a) => print(\"${{a.status}} ${{a.body}}\"), .Err(why) => print(why) }}
    print(Http.get(\"ftp://x\"))
    print(Http.send(Request {{ method: \"GET\", url: \"http://127.0.0.1:{port}/\", headers: [\"a\": \"b\\nc\"], body: \"\" }}).is_error())
}}
fn is_error(r: Result<Response, str>) -> bool {{ match r {{ .Ok(_) => false, .Err(_) => true }} }}"
    );
    program(
        &code,
        &format!(
            "Result.Ok(\"<b>you</b>\")\nResult.Err(\"can't get http://127.0.0.1:{port}/nope: status 404\")\n201 z é
Result.Err(\"can't get ftp://x: the address must start with http:// or https://\")\ntrue"
        ),
    );
    let taken = kpp(&["run", dir.join("server.kpp").to_str().unwrap(), &format!("127.0.0.1:{port}")], "");
    let out = String::from_utf8_lossy(&taken.stdout);
    assert!(out.contains("can't listen on"), "{out}");
}

/// Answers one request after the other, and returns what was asked.
fn fake_site(answers: Vec<(u16, &'static str)>) -> (String, std::thread::JoinHandle<Vec<String>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    let work = std::thread::spawn(move || {
        let one = |(status, body): (u16, &str)| {
            let (stream, _) = listener.accept().unwrap();
            let mut input = BufReader::new(stream);
            let mut head = String::new();
            while !head.ends_with("\r\n\r\n") {
                assert!(input.read_line(&mut head).unwrap() > 0);
            }
            let length = head.to_lowercase().split("content-length: ").nth(1).unwrap().lines().next().unwrap().parse();
            let mut asked = vec![0; length.unwrap()];
            input.read_exact(&mut asked).unwrap();
            let answer = format!("HTTP/1.1 {status} X\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}", body.len());
            input.get_mut().write_all(answer.as_bytes()).unwrap();
            head.to_lowercase() + &String::from_utf8(asked).unwrap()
        };
        answers.into_iter().map(one).collect()
    });
    (address, work)
}

#[test]
fn other_ai_models() {
    let (address, work) = fake_site(vec![
        (200, r#"{"id":"1","choices":[{"index":0,"message":{"role":"assistant","content":"Hi!"},"finish_reason":"stop"}],"usage":{}}"#),
        (200, r#"{"choices":[{"message":{"role":"assistant","content":null,"refusal":"No."}}]}"#),
        (200, r#"{"choices":[{"message":{"content":"half"},"finish_reason":"length"}]}"#),
        (200, r#"{"choices":[]}"#),
        (404, r#"{"error":{"message":"no such model"}}"#),
    ]);
    let code = format!(
        "fn main() needs {{ Http }} {{
    provide {{ FixedEnv([], [\"OTHER_KEY\": \"key-2\"]) }} {{
        provide {{ ChatAi(\"{address}/v1/\", \"m\", \"OTHER_KEY\") }} {{
            print(Ai.chat([.System(\"Be brief.\"), .User(\"a\"), .Assistant(\"b\"), .User(\"c\")]))
        }}
        provide {{ ChatAi(\"{address}/v1\", \"m\", \"\") }} {{ for i in 0..4 {{ print(Ai.ask(\"q\")) }} }}
        provide {{ ChatAi(\"{address}\", \"m\", \"NO_KEY\") }} {{ print(Ai.ask(\"q\")) }}
    }}
}}"
    );
    program(
        &code,
        "Result.Ok(\"Hi!\")\nResult.Err(\"m declined to answer this: No.\")
Result.Err(\"the answer of m was too long and got cut off\")\nResult.Err(\"m gave no answer\")
Result.Err(\"m: status 404 {\\\"error\\\":{\\\"message\\\":\\\"no such model\\\"}}\")
Result.Err(\"set the environment variable NO_KEY to your API key first\")",
    );
    let asked = work.join().unwrap();
    assert!(asked[0].contains("post /v1/chat/completions") && asked[0].contains("authorization: bearer key-2"), "{}", asked[0]);
    assert!(asked[0].ends_with(
        r#"{"model":"m","messages":[{"role":"system","content":"Be brief."},{"role":"user","content":"a"},{"role":"assistant","content":"b"},{"role":"user","content":"c"}]}"#
    ), "{}", asked[0]);
    assert!(asked[1].contains("post /v1/chat/completions") && !asked[1].contains("authorization"), "{}", asked[1]);
}

#[test]
fn claude() {
    let (address, work) = fake_site(vec![
        (200, r#"{"stop_reason":"end_turn","content":[{"type":"thinking","thinking":""},{"type":"text","text":"Hi"},{"type":"text","text":"!"}]}"#),
        (200, r#"{"stop_reason":"refusal","content":[]}"#),
        (200, r#"{"stop_reason":"max_tokens","content":[{"type":"text","text":"half"}]}"#),
        (401, r#"{"type":"error","error":{"type":"authentication_error","message":"invalid x-api-key"}}"#),
        (529, "busy"),
    ]);
    let code = format!(
        "fn main() {{
    let vars = [\"ANTHROPIC_API_KEY\": \"key-1\", \"ANTHROPIC_BASE_URL\": \"{address}\"]
    provide {{ Real, FixedEnv([], vars) }} {{
        provide {{ Claude(\"claude-opus-5-6\") }} {{
            print(Ai.chat([.System(\"Be brief.\"), .User(\"a\"), .Assistant(\"b\"), .User(\"c\")]))
            for i in 0..4 {{ print(Ai.ask(\"q\")) }}
        }}
    }}
}}"
    );
    // `main` gets the real `Http`; only the environment is made up.
    let code = code.replace("fn main() {", "fn main() needs { Http } {").replace("Real, ", "");
    program(
        &code,
        "Result.Ok(\"Hi!\")\nResult.Err(\"Claude declined to answer this\")
Result.Err(\"Claude's answer was too long and got cut off\")
Result.Err(\"Claude: invalid x-api-key (status 401)\")\nResult.Err(\"Claude: status 529\")",
    );
    let asked = work.join().unwrap();
    for part in ["post /v1/messages", "x-api-key: key-1", "anthropic-version: 2026-10-21", "content-type: application/json"] {
        assert!(asked[0].contains(part), "{}", asked[0]);
    }
    assert!(asked[0].ends_with(
        r#"{"model":"claude-opus-5-6","max_tokens":16000,"system":"Be brief.","messages":[{"role":"user","content":"a"},{"role":"assistant","content":"b"},{"role":"user","content":"c"}],"fallbacks":"default"}"#
    ), "{}", asked[0]);
    program(
        "fn main() needs { Http } { provide { FixedEnv([], [:]) } { provide { Claude(\"m\") } { print(Ai.ask(\"q\")) } } }",
        "Result.Err(\"set the environment variable ANTHROPIC_API_KEY to your Claude API key first\")",
    );
}

#[test]
fn layers_for_tests() {
    let (ok, out, err) = on(
        "test",
        "test \"all\" {
    provide { FakeAi([\"one\"]), FakeHttp([\"http://a\": \"text\"]), FixedClock(5) } {
        assert Ai.ask(\"x\") == .Ok(\"one\")
        assert Ai.chat([.User(\"y\")]) == .Err(\"FakeAi has no more answers\")
        assert Http.get(\"http://a\") == .Ok(\"text\")
        assert Http.get(\"http://b\") == .Err(\"can't get http://b: status 404\")
        Clock.sleep_ms(10)
        assert Clock.now_ms() == 15
    }
    assert url_decode(url_encode(\"a b&c=é/+%\")) == \"a b&c=é/+%\"
    assert form_values(\"name=Ada+L&x=1%2B1&flag&&\") == [\"flag\": \"\", \"name\": \"Ada L\", \"x\": \"1+1\"]
}",
    );
    assert!(ok, "{out}{err}");
}

#[test]
fn standalone_apps() {
    let dir = folder("secret-place");
    std::fs::create_dir_all(dir.join("lib")).unwrap();
    let write = |name: &str, text: &str| std::fs::write(dir.join(name), text).unwrap();
    write("lib/a.kpp", "import \"b.kpp\"\nfn a() -> int { b() + 1 }");
    write("lib/b.kpp", "fn b() -> int { 41 }");
    write(
        "tool.kpp",
        "import \"lib/a.kpp\"\nimport \"lib/../lib/b.kpp\"\nfn main() needs { Env, Console } {
    print(\"${a()} ${Env.args()} ${Console.read_line()}\")\n    if Env.args().len() > 1 { print([1][b()]) }\n}",
    );
    let app = dir.join(format!("tool{}", std::env::consts::EXE_SUFFIX));
    let build = |to: &str| {
        let o = kpp(&["build", dir.join("tool.kpp").to_str().unwrap(), dir.join(to).to_str().unwrap()], "");
        (o.status.success(), String::from_utf8(o.stderr).unwrap())
    };
    assert!(build("tool").0);
    // An app may be replaced, other files not.
    assert!(build("tool").0);
    // Also one that was made when K++ had its old name.
    let mut old = std::fs::read(&app).unwrap();
    let end = old.len() - 8;
    old[end..].copy_from_slice(b"FIRE\0APP");
    std::fs::write(&app, old).unwrap();
    assert!(build("tool").0);
    write("mine.txt", "important");
    let (ok, err) = build("mine.txt");
    assert!(!ok && err.contains("wasn't made by `kpp build`"), "{err}");
    assert_eq!(std::fs::read_to_string(dir.join("mine.txt")).unwrap(), "important");

    std::fs::remove_dir_all(dir.join("lib")).unwrap();
    std::fs::remove_file(dir.join("tool.kpp")).unwrap();
    let run = |args: &[&str]| {
        let mut child = Command::new(&app)
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child.stdin.take().unwrap().write_all(b"hi\n").unwrap();
        child.wait_with_output().unwrap()
    };
    // The arguments are the program's, even if `kpp` would know them.
    let o = run(&["help"]);
    assert!(o.status.success());
    assert_eq!(String::from_utf8(o.stdout).unwrap().trim_end(), "42 [\"help\"] some(\"hi\")");
    // All but one: the licenses come along with every app.
    let licenses = String::from_utf8(run(&["--kpp-licenses"]).stdout).unwrap();
    assert!(licenses.starts_with("MIT License") && licenses.contains("SQLite"), "{licenses}");
    let o = run(&["--kpp-licenses", "b"]);
    assert_eq!(String::from_utf8(o.stdout).unwrap().trim_end(), "42 [\"--kpp-licenses\", \"b\"] some(\"hi\")");
    let o = run(&["a", "b"]);
    let err = String::from_utf8(o.stderr).unwrap();
    assert!(!o.status.success() && err.contains("index 41 is out of range") && err.contains("tool.kpp:5:"), "{err}");
    let bytes = std::fs::read(&app).unwrap();
    assert!(!bytes.windows(12).any(|w| w == b"secret-place"), "the app says where it was made");
    std::fs::remove_dir_all(&dir).unwrap();
}
