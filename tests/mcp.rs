//! `fire mcp`, which AI apps talk to.

use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::time::{Duration, Instant};

struct Client {
    child: Child,
    to: Option<ChildStdin>,
    from: BufReader<ChildStdout>,
}

impl Drop for Client {
    fn drop(&mut self) {
        self.to = None;
        let _ = self.child.wait();
    }
}

const NEW: &str = r#""_meta":{"io.modelcontextprotocol/protocolVersion":"2026-07-28","io.modelcontextprotocol/clientCapabilities":{}}"#;

impl Client {
    fn start(args: &[&str]) -> Client {
        let mut child = Command::new(env!("CARGO_BIN_EXE_fire"))
            .arg("mcp")
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let (to, from) = (child.stdin.take(), BufReader::new(child.stdout.take().unwrap()));
        Client { child, to, from }
    }

    fn send(&mut self, line: &str) {
        writeln!(self.to.as_mut().unwrap(), "{line}").unwrap();
    }

    fn read(&mut self) -> String {
        let mut line = String::new();
        self.from.read_line(&mut line).unwrap();
        line
    }

    /// Asks for this, with parameters as the inside of a JSON object.
    fn ask(&mut self, method: &str, params: &str) -> String {
        self.send(&format!(r#"{{"jsonrpc":"2.0","id":7,"method":"{method}","params":{{{params}}}}}"#));
        let answer = self.read();
        assert!(answer.starts_with(r#"{"jsonrpc":"2.0","id":7,"#), "{answer}");
        answer
    }

    fn tool(&mut self, name: &str, code: &str, more: &str) -> String {
        let code = code.replace('\\', "\\\\").replace('"', "\\\"").replace('\n', "\\n");
        self.ask("tools/call", &format!(r#"{NEW},"name":"{name}","arguments":{{"code":"{code}"{more}}}"#))
    }
}

#[track_caller]
fn has(answer: &str, parts: &[&str]) {
    for part in parts {
        assert!(answer.contains(part), "wanted {part}\n{answer}");
    }
}

const FINE: &str = r#""isError":false"#;
const FAILED: &str = r#""isError":true"#;

#[test]
fn both_kinds_of_clients() {
    let mut c = Client::start(&[]);
    has(&c.ask("tools/list", ""), &["-32602", "protocolVersion"]);
    has(&c.ask("server/discover", NEW), &[r#""resultType":"complete""#, r#""supportedVersions":["2026-07-28"]"#, "fire_guide"]);
    let list = c.ask("tools/list", NEW);
    has(&list, &["fire_guide", "fire_check", "fire_run", "fire_test", "inputSchema", "ttlMs", "cacheScope"]);
    has(&c.ask("tools/list", &NEW.replace("2026-07-28", "1900-01-01")), &["-32022", r#""requested":"1900-01-01""#]);
    has(&c.ask("tools/list", &NEW.replace("clientCapabilities", "x")), &["-32602", "clientCapabilities"]);
    has(&c.ask("initialize", r#""protocolVersion":"2025-06-18""#), &[r#""protocolVersion":"2025-06-18""#, "serverInfo"]);
    c.send(r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#);
    let list = c.ask("tools/list", "");
    assert!(list.contains("fire_run") && !list.contains("ttlMs"), "{list}");
    has(&c.ask("ping", ""), &[r#""result":{}"#]);
    has(&c.ask("resources/list", ""), &["-32601"]);
    for (line, code) in [("nonsense", "-32700"), ("[]", "-32600"), (r#"{"id":null,"method":"ping"}"#, "-32600")] {
        c.send(line);
        has(&c.read(), &[code]);
    }
    has(&c.ask("initialize", r#""protocolVersion":"?""#), &[r#""protocolVersion":"2025-11-25""#]);
}

#[test]
fn tools() {
    let mut c = Client::start(&[]);
    has(&c.tool("fire_guide", "", ""), &["Fire for AI models", FINE]);
    has(&c.tool("fire_guide", "", r#","topic":"json""#), &["## JSON", FINE]);
    has(&c.tool("fire_guide", "", r#","topic":"nonsense""#), &["says nothing about", FAILED]);
    has(&c.tool("fire_check", "fn main() {}", ""), &["no errors", FINE]);
    has(&c.tool("fire_check", "fn main() { print(x) }", ""), &["unknown name `x`", "main.fire:1:19", FAILED]);
    let code = "import \"lib/a.fire\"\nfn main() needs { Console } { print(\"${a()} ${Console.read_line()}\") }";
    let more = r#","input":"é\nx","files":{"lib/a.fire":"import \"../b.fire\"\nfn a() -> int { b() }","b.fire":"fn b() -> int { 7 }"}"#;
    has(&c.tool("fire_run", code, more), &["7 some(\\\"é\\\")\\n", FINE]);
    let code = "test \"one\" { assert 1 == 1 }\ntest \"two\" { assert 1 == 2 }";
    has(&c.tool("fire_test", code, ""), &["1 passed, 1 failed", FAILED]);
    has(&c.tool("fire_test", code, r#","filter":"one""#), &["1 passed, 0 failed", FINE]);
    has(&c.tool("fire_run", "", ""), &["no `main` function", FAILED]);
    has(&c.tool("nope", "", ""), &["-32602", "Unknown tool: nope"]);
    has(&c.tool("fire_run", "", r#","seconds":100"#), &["from 1 to 60", FAILED]);
    has(&c.tool("fire_run", "", r#","files":{"a":1}"#), &["`files` must be", FAILED]);
    has(&c.ask("tools/call", &format!(r#"{NEW},"name":"fire_run""#)), &["`code` is missing", FAILED]);
}

#[test]
fn limits() {
    let mut c = Client::start(&[]);
    let here = std::path::Path::new("Cargo.toml").canonicalize().unwrap();
    let here = here.display().to_string().replace('\\', "/");
    has(&c.tool("fire_run", &format!("import \"{here}\"\nfn main() {{}}"), ""), &["isn't one of the given files", FAILED]);
    for (name, call) in [("Fs", "Fs.read_text(\"Cargo.toml\")"), ("Env", "Env.get(\"PATH\")"), ("Http", "Http.get(\"http://localhost\")")] {
        let code = format!("fn main() needs {{ {name} }} {{ print({call}) }}");
        has(&c.tool("fire_run", &code, ""), &[&format!("isn't allowed to use `{name}`"), FAILED]);
    }
    has(&c.tool("fire_run", "fn main() { print(1)\nwhile true { } }", r#","seconds":1"#), &["1\\nerror: stopped, because it was still running after 1 s", FAILED]);
    has(&c.tool("fire_run", "fn main() { while true { print(\"aaaaaaaaaaaaaaaaaaaaaaaaaa\") } }", ""), &["more than 100 KB", FAILED]);
    if cfg!(any(windows, target_os = "linux")) {
        has(&c.tool("fire_run", "fn main() { let mut x = [1]\nwhile true { x += x } }", ""), &["more than 1 GB of memory", FAILED]);
    }

    // A canceled request gets no answer, so the next answer is for the next request.
    c.send(&format!(
        r#"{{"jsonrpc":"2.0","id":"slow","method":"tools/call","params":{{{NEW},"name":"fire_run","arguments":{{"code":"fn main() {{ while true {{ }} }}","seconds":60}}}}}}"#
    ));
    c.send(r#"{"jsonrpc":"2.0","method":"notifications/cancelled","params":{"requestId":"slow"}}"#);
    has(&c.ask("ping", ""), &["result"]);

    // It ends when the app closes the connection, even if a program is running.
    c.send(&format!(
        r#"{{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{{{NEW},"name":"fire_run","arguments":{{"code":"fn main() {{ while true {{ }} }}","seconds":60}}}}}}"#
    ));
    let start = Instant::now();
    c.to = None;
    assert!(c.child.wait().unwrap().success());
    assert!(start.elapsed() < Duration::from_secs(20));
}

/// A library can do anything, so AI apps may only use them when the person said so.
#[test]
fn libraries_of_c() {
    let c = "service C from \"c\" { fn abs(n: i32) -> i32 }\n";
    let run = format!("{c}fn main() needs {{ C }} {{ print(C.abs(-5)) }}");
    let hidden = format!("{c}fn main() {{ provide {{ C }} {{ print(C.abs(-5)) }} }}");
    let test = format!("{c}test \"real\" {{ provide {{ C }} {{ assert C.abs(-5) == 5 }} }}");
    let layer = format!("{c}layer Fake: C {{ fn abs(n: int) -> int {{ 7 }} }}\ntest \"fake\" {{ provide {{ Fake }} {{ assert C.abs(-5) == 7 }} }}");
    let mut none = Client::start(&[]);
    has(&none.tool("fire_run", &run, ""), &["isn't allowed to use `C`", "fire mcp --allow C", FAILED]);
    has(&none.tool("fire_run", &hidden, ""), &["isn't allowed to use the library `c`", FAILED]);
    has(&none.tool("fire_test", &test, ""), &["isn't allowed to use the library `c`", FAILED]);
    has(&none.tool("fire_run", "import \"memory\"\nfn main() needs { Memory } { allocate(5) }", ""), &["isn't allowed to use `Memory`", FAILED]);
    has(&none.tool("fire_test", &layer, ""), &["1 passed", FINE]);
    let mut all = Client::start(&["--allow", "C"]);
    has(&all.tool("fire_run", &run, ""), &["5", FINE]);
    has(&all.tool("fire_run", &hidden, ""), &["5", FINE]);
    has(&all.tool("fire_test", &test, ""), &["1 passed", FINE]);
    has(&all.tool("fire_run", "service X from \"C:/x/nothing\" { fn f() }\nfn main() needs { X } { X.f() }", ""), &["isn't one of the system's libraries", FAILED]);
}

#[test]
fn allowed_services() {
    let mut c = Client::start(&["--allow", "Fs, Env"]);
    let code = "fn main() needs { Fs, Env } { print((Fs.read_text(\"Cargo.toml\") ?? \"\").contains(\"fire\"))\nprint(Env.args()) }";
    has(&c.tool("fire_run", code, ""), &["true\\n[]", FINE]);
    has(&c.tool("fire_run", "fn main() needs { Http } { }", ""), &["isn't allowed to use `Http`", FAILED]);
    let o = Command::new(env!("CARGO_BIN_EXE_fire")).args(["mcp", "--allow", "Everything"]).output().unwrap();
    assert!(!o.status.success() && String::from_utf8(o.stderr).unwrap().contains("`Everything` isn't a service"));
}
