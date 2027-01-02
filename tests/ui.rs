//! Pages, live apps, pictures and windows: what `import "ui"` and the services around it do.

mod common;

use common::*;
use std::process::Command;

const APP: &str = r#"import "ui"
struct New { name: str, size: int }
enum Msg { Add(New), Drop(int), Clear, Crash }
fn update(names: [str], msg: Msg) -> [str] {
    match msg {
        .Add(n) => names + ["${n.name}/${n.size}"]
        .Drop(i) => names.slice(0, i) + names.slice(i + 1, names.len())
        .Clear => []
        .Crash => [names[99]]
    }
}
fn view(names: [str]) -> Page {
    let mut blocks = [form(Msg.Add(New { name: "", size: 1 }), [field("Name", "name"), field("Size", "size"), submit("Add")])]
    for i, name in names { blocks.push(item([text(name), button("Drop", Msg.Drop(i))]).key(name)) }
    page("Names (${names.len()})", theme(.Dusk), blocks).every(1000, Msg.Clear).on_key("c", Msg.Clear)
}
fn main() needs { Server, Env, Random, Fs } {
    let own = app(["first"], update, view)
    let shared = saved_app(Env.args()[1], ["start"], update, view)
    print(Server.listen(Env.args()[0], r => match r.path() {
        "/shared" => shared(r)
        "/file" => folder_reply(Env.args()[2], r.query().get("name") ?? "")
        _ => own(r)
    }))
}"#;

fn get(port: u16, path: &str, cookie: &str) -> String {
    talk(port, format!("GET {path} HTTP/1.1\r\nHost: x\r\nCookie: {cookie}\r\nConnection: close\r\n\r\n").as_bytes())
}

fn post(port: u16, path: &str, cookie: &str, head: &str, body: &str) -> String {
    let n = body.len();
    talk(port, format!("POST {path} HTTP/1.1\r\nHost: x\r\nCookie: {cookie}\r\n{head}Content-Length: {n}\r\nConnection: close\r\n\r\n{body}").as_bytes())
}

/// The name of the visitor that an app hands out.
fn cookie(answer: &str) -> String {
    let at = answer.find("fire=").expect("sets a cookie");
    answer[at..].split(';').next().unwrap().to_string()
}

#[test]
fn live_apps() {
    let dir = folder("live");
    let saved = dir.join("saved.json");
    std::fs::write(dir.join("dot.png"), [0x89, b'P', 0, 255]).unwrap();
    std::fs::write(dir.join("secret.fire"), "secret").unwrap();
    std::fs::create_dir_all(dir.join("inner")).unwrap();
    let (_server, port) = start_server_with(&dir, APP, &[saved.to_str().unwrap(), dir.to_str().unwrap()]);
    const SEND: &str = "x-fire: 1\r\n";

    // Each visitor has values of their own.
    let first = get(port, "/", "");
    assert!(first.contains("first") && first.contains("HttpOnly; SameSite=Lax") && first.contains("<title>Names (1)"), "{first}");
    let (ada, bo) = (cookie(&first), cookie(&get(port, "/", "")));
    assert_ne!(ada, bo);
    let answer = post(port, "/", &ada, SEND, r#"{"Add":{"name":"<b>&'\"","size":3}}"#);
    assert!(answer.contains("Names (2)") && answer.contains("&lt;b&gt;&amp;") && !answer.contains("<b>"), "{answer}");
    assert!(get(port, "/", &ada).contains("&lt;b&gt;") && !get(port, "/", &bo).contains("&lt;b&gt;"));
    assert!(post(port, "/", &ada, SEND, r#"{"Drop":0}"#).contains("Names (1)"));

    // What an app doesn't expect changes nothing.
    assert!(post(port, "/", &ada, SEND, r#"{"Drop":"x"}"#).contains(" 422 "));
    assert!(post(port, "/", &ada, SEND, "\"Crash\"").contains(" 500 "));
    assert!(post(port, "/", &ada, "", "\"Clear\"").contains(" 405 "), "other websites can't send messages");
    assert!(post(port, "/", "fire=unknown", SEND, "\"Clear\"").contains(" 409 "));
    assert!(get(port, "/", &ada).contains("Names (1)"));

    // This one is shared and stays in a file.
    let eve = cookie(&get(port, "/shared", ""));
    post(port, "/shared", &eve, SEND, r#"{"Add":{"name":"kept","size":1}}"#);
    assert_eq!(std::fs::read_to_string(&saved).unwrap(), r#"["start","kept/1"]"#);
    assert!(get(port, "/shared", "").contains("kept/1"));
    std::fs::write(&saved, "{broken").unwrap();
    assert!(get(port, "/shared", "").contains(" 500 "));
    assert_eq!(std::fs::read_to_string(&saved).unwrap(), "{broken", "a file that can't be read is never replaced");

    // Files, but none that a website shouldn't give away.
    let picture = get(port, "/file?name=dot.png", "");
    assert!(picture.contains("content-type: image/png") && picture.contains("content-length: 4") || picture.contains("Content-Length: 4"), "{picture}");
    assert!(!picture.contains("transfer-encoding"));
    for name in ["secret.fire", "inner/../dot.png", "..%2Fdot.png", "%252e%252e/dot.png", "C:/dot.png", "missing.png", "dot.png%00.png"] {
        assert!(get(port, &format!("/file?name={name}"), "").contains(" 404 "), "{name}");
    }
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn pages() {
    program(
        r##"import "ui"
fn has(ui: Ui, want: str) { if !to_html(ui).contains(want) { print("${to_html(ui)} has no ${want}") } }
fn main() {
    print(to_html(text("a < b & 'c'").class("x").class("y").id("z")))
    print(to_html(field("Age", "age").kind("number").value("3").optional().limit(2)))
    print(to_html(choice("Color", "c", ["red", "blue"]).value("blue")))
    print(to_html(check("On", "on", true).sends(some(1))))
    for url in ["javascript:alert(1)", " JaVaScRiPt:x", "data:text/html,x", "vbscript:x"] { has(link("a", url), "href='#'") }
    for url in ["https://a.com/?b=c:d", "/a", "#a", "a/b:c", "mailto:a@b.c", "?x=:"] { has(link("a", url), "href='${url}'") }
    let html = page_html(page("T</title><script>", theme(.Paper), [text("hi")]).with_script("let a = '</script>'"))
    print(html.contains("T</title>"))
    print(html.split("<script>").len())
    print(html.contains("--on-color:#eef1ec"))

    // A page with a second theme for the dark, and one without.
    let both = page_html(page("T", theme(.Paper), [look_button("Dark")]).with_dark(theme(.Dusk)))
    let night = both.split("@media screen and (prefers-color-scheme:dark){:root:not([data-look=light]){color-scheme:dark;")
    print("${night.len()} ${night[1].contains("--ground:#1b3444")} ${both.contains(":root[data-look=dark]{color-scheme:dark;")}")
    print("${both.contains(":root{color-scheme:light;")} ${html.contains("data-look=dark")}")
    has(copy_button("Copy <it>", "a < 'b'\nc"), "aria-label='Copy &lt;it&gt;' class='button icon-only two' data-copy='a &lt; &#39;b&#39;\nc'")
    has(look_button("Dark"), "aria-label='Dark' class='button icon-only two' data-look-button title='Dark'")
}"##,
        "<p class='x y' id='z'>a &lt; b &amp; &#39;c&#39;</p>
<label class='field'><span>Age</span><input autocomplete='off' maxlength='2' name='age' type='number' value='3'></label>
<label class='field'><span>Color</span><select name='c'><option value='red'>red</option><option selected value='blue'>blue</option></select></label>
<label class='check'><input checked data-do='1' name='on' type='checkbox'><span>On</span></label>
false
3
true
2 true true
true false",
    );
}

/// The parts for apps, with values at the edges.
#[test]
fn app_blocks() {
    program(
        r##"import "ui"
enum M { A, B(int) }
fn main() {
    print(to_html(nav_button(.Home, "Start", M.A, true)).contains("aria-current='page'"))
    print(to_html(tabs(["a", "b"], [M.B(1), M.B(2)], 1)).split("aria-pressed='true'").len())
    print(to_html(trend("Sales", "9", -3.25)).contains("↓ 3.3%"))
    for values in [[], [5.0], [0.0, 0.0], [-2.0, 4.0]] { print(to_html(line_chart(["x"], values)).contains("NaN")) }
    print(to_html(line_chart(["x", "y"], [1.0, 3.0])).contains("aria-label='x 1.0, y 3.0'"))
    print(to_html(toggle("Sound", "", "s", true)))
    print([to_html(person("ada van winter", "")), to_html(person("", ""))].map(h => h.contains(">AV<")))
    print(to_html(long_field("T", "t").value("\na")))
}"##,
        "true\n2\ntrue\nfalse\nfalse\nfalse\nfalse\ntrue
<label class='toggle'><span class='about'><span>Sound</span></span><input checked name='s' role='switch' type='checkbox'></label>
[true, false]
<label class='field'><span>T</span><textarea name='t' required rows='3'>\n\na</textarea></label>",
    );
}

/// Text on buttons can be read in every theme.
#[test]
fn readable_themes() {
    program(
        "import \"ui\"
fn main() {
    for look in [Look.Dusk, .Paper, .Bloom, .Signal, .Plum, .Meadow, .Night, .Day, .Aurora, .Sand] {
        let t = theme(look)
        let css = page_html(page(\"x\", t, []))
        let at = (css.find(\"--on-color:\") ?? 0) + 11
        let on = css.slice(at, at + 7)
        for pair in [[t.ink, t.ground], [t.soft, t.ground], [t.ink, t.raised], [t.soft, t.raised], [on, t.accent]] {
            if ratio(pair[0], pair[1]) < 4.5 { print(\"${look} ${pair} ${ratio(pair[0], pair[1])}\") }
        }
        if ratio(t.accent, t.ground) < 3.0 { print(\"${look}: the accent can't be seen\") }
    }
    print(\"done\")
}
fn part(n: int) -> float {
    let c = n.to_float() / 255.0
    if c <= 0.04 { c / 12.92 } else { ((c + 0.055) / 1.055).pow(2.4) }
}
fn light(c: str) -> float {
    let d = c.chars().map(x => \"0123456789abcdef\".find(x) ?? 0)
    0.2126 * part(d[1] * 16 + d[2]) + 0.7152 * part(d[3] * 16 + d[4]) + 0.0722 * part(d[5] * 16 + d[6])
}
fn ratio(a: str, b: str) -> float {
    let all = [light(a) + 0.05, light(b) + 0.05].sort()
    all[1] / all[0]
}",
        "done",
    );
}

#[test]
fn page_mistakes() {
    let ui = |body: &str| format!("import \"ui\"\nstruct N {{ name: str, age: int }}\nenum Msg {{ Add(N) }}\nfn main() {{ {body} }}");
    let (ok, _, err) = on("run", &ui("print(form(Msg.Add(N { name: \"\", age: 0 }), [field(\"a\", \"name\"), field(\"b\", \"ages\")]))"));
    assert!(!ok && err.contains("the form has a field \"ages\", but its message has no such field"), "{err}");
    rejects("fn main() { print(heading(\"x\")) }", "heading");
    // Names of the library can be used for something else.
    program("import \"ui\"\nfn text(x: int) -> int { x + 1 }\nstruct Page { a: int }\nfn main() { print(text(1))\nprint(Page { a: 1 })\nprint(to_html(quiet(\"q\"))) }", "2\nPage { a: 1 }\n<p class='quiet'>q</p>");
    rejects("import \"ui\"\nstruct S { f: fn() -> int }\nenum M { A }\nfn main() needs { Random } { let a = app(S { f: () => 1 }, (s: S, m: M) => s, (s: S) => page(\"\", theme(.Dusk), [])) }", "a function can't be turned into JSON");
}

/// With a browser that ends at once, showing a window ends too.
#[test]
fn windows() {
    let dir = folder("window");
    let file = dir.join("window.fire");
    std::fs::write(&file, "import \"ui\"\nfn main() needs { Window } { print(Window.show(300, 200, r => page_reply(200, page(\"x\", theme(.Dusk), [])))) }").unwrap();
    let run = |exe: &str, args: &[&str]| {
        let o = Command::new(exe).args(args).env("FIRE_BROWSER", env!("CARGO_BIN_EXE_fire")).output().unwrap();
        String::from_utf8_lossy(&o.stdout).into_owned() + &String::from_utf8_lossy(&o.stderr)
    };
    assert_eq!(run(env!("CARGO_BIN_EXE_fire"), &["run", file.to_str().unwrap()]).trim_end(), "Result.Ok(())");
    let made = run(env!("CARGO_BIN_EXE_fire"), &["build", file.to_str().unwrap(), dir.join("app").to_str().unwrap()]);
    let exe = dir.join(format!("app{}", std::env::consts::EXE_SUFFIX));
    let bytes = std::fs::read(&exe).expect(&made);
    if cfg!(windows) {
        let head = u32::from_le_bytes(bytes[0x3C..0x40].try_into().unwrap()) as usize;
        assert_eq!(bytes[head + 92], 2, "a program with a window needs no console");
        assert_eq!(run(exe.to_str().unwrap(), &[]).trim_end(), "Result.Ok(())");
    }
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn pictures() {
    let picture = |fields: &str| format!("print(to_png(Picture {{ {fields} }}).base64())");
    prints(&picture("width: 2, colors: [\"#f00\", \"#00ff00\"], points: [0, 1, 1, 0]"),
        "iVBORw0KGgoAAAANSUhEUgAAAAIAAAACCAMAAABFaP0WAAAABlBMVEX/AAAA/wDSh+9xAAAADklEQVR4AWNgYGRgZAAAAAwAA2v567wAAAAASUVORK5CYII=");
    stops(&picture("width: 2, colors: [\"#000\"], points: [0, 0, 0]"), "3 points don't make a picture with a width of 2");
    stops(&picture("width: 1, colors: [\"#000\"], points: [1]"), "point 0 has color 1, but there are only 1 colors");
    stops(&picture("width: 1, colors: [\"#000\"], points: [-1]"), "point 0 has color -1");
    stops(&picture("width: 1, colors: [\"red\"], points: [0]"), "\"red\" isn't a color");
    stops(&picture("width: 1, colors: [], points: [0]"), "1 to 256 colors");
    stops(&picture("width: 0, colors: [\"#000\"], points: []"), "0 points don't make a picture");
}
