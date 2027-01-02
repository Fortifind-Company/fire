//! Windows for desktop apps: `import "desktop"` and the service behind it. Real windows need a screen,
//! so what is tested here is everything around them.

mod common;

use common::*;
#[cfg(target_os = "linux")]
use std::process::Command;

#[test]
fn library() {
    program(
        "import \"desktop\"
enum Msg { Open(str), Quit }
fn main() {
    let w = window(\"Notes\", 800, 600).with_least_size(300, 200).with_dark_frame()
        .with_menu(\"File\", [command(\"Open\", \"Ctrl+O\", Msg.Open(\"\")), menu_line(), quit_command(\"Quit\")])
        .with_tray([command(\"Show\", \"\", Msg.Quit)]).with_close(Msg.Quit)
    print(w.menus[0].commands.map(c => \"${c.what} ${c.message}\"))
    print(\"${w.has_tray} ${w.on_close} ${w.least_width} ${w.dark} ${w.fixed}\")
}",
        "[\"send {\\\"Open\\\":\\\"\\\"}\", \"line \", \"quit \"]\ntrue \"Quit\" 300 true false",
    );
    rejects("import \"desktop\"\nfn main() { Desktop.tell(\"a\", \"b\") }", "needs the service `Desktop`");
}

#[test]
fn in_tests() {
    let code = "fn work() -> str needs { Desktop } {
    Desktop.copy(\"x\")
    let file = Desktop.open_file(\"Open\", [\"txt\"]) ?? \"nothing\"
    \"${file} ${Desktop.open_files(\"More\", [])} ${Desktop.ask(\"Sure?\", \"\")} ${Desktop.save_file(\"Save\", \"a\", []) ?? \"no\"} ${Desktop.paste() ?? \"\"}\"
}
fn main() { provide { FakeDesktop([\"a.txt\", \"b.txt\", \"yes\", \"\"]) } { print(work()) } }";
    program(code, "a.txt [\"b.txt\"] true no x");
    let (ok, _, err) = on("run", "fn main() { provide { FakeDesktop([]) } { Desktop.ask(\"Sure?\", \"\") } }");
    assert!(!ok && err.contains("no more answers"), "{err}");
}

/// Without a screen or the library for it, a program hears why and can go on.
#[test]
#[cfg(target_os = "linux")]
fn without_a_screen() {
    let dir = folder("screen");
    let file = dir.join("a.fire");
    std::fs::write(&file, "import \"desktop\"\nfn main() needs { Desktop } {\nmatch run_app(window(\"a\", 300, 200), r => text_reply(200, \"\")) { .Ok(_) => print(\"shown\"), .Err(why) => print(\"no: ${why}\") }\nDesktop.tell(\"a\", \"b\") }").unwrap();
    let o = Command::new(env!("CARGO_BIN_EXE_fire")).args(["run", file.to_str().unwrap()]).env_remove("DISPLAY").env_remove("WAYLAND_DISPLAY").output().unwrap();
    let (out, err) = (String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr));
    assert!(out.starts_with("no: ") && out.contains("window"), "{out}{err}");
    assert!(!o.status.success() && err.contains("window") && !err.contains("panicked"), "{out}{err}");
    std::fs::remove_dir_all(&dir).unwrap();
}

/// A page in a window belongs to that window. Other programs on this computer can't read it.
#[test]
#[cfg(target_os = "linux")]
fn private_pages() {
    use std::os::unix::fs::PermissionsExt;
    let dir = folder("private");
    let (file, browser, noted) = (dir.join("a.fire"), dir.join("browser.sh"), dir.join("address"));
    std::fs::write(&file, "fn main() needs { Window } { print(Window.show(300, 200, r => text_reply(200, \"secret ${r.url}\"))) }").unwrap();
    std::fs::write(&browser, format!("#!/bin/sh\necho \"$1\" > '{}.new'\nmv '{0}.new' '{0}'\nsleep 20\n", noted.display())).unwrap();
    std::fs::set_permissions(&browser, std::fs::Permissions::from_mode(0o755)).unwrap();
    let run = Command::new(env!("CARGO_BIN_EXE_fire")).args(["run", file.to_str().unwrap()]).env("FIRE_BROWSER", &browser).env("HOME", &dir).spawn().unwrap();
    let _run = Running(run);
    let mut tries = (0..200).map(|_| {
        std::thread::sleep(std::time::Duration::from_millis(50));
        std::fs::read_to_string(&noted).ok()
    });
    let address = tries.find_map(|t| t).expect("the browser starts");
    let (host, key) = address.trim().strip_prefix("--app=http://").unwrap().split_once("/?").unwrap();
    let port: u16 = host.rsplit(':').next().unwrap().parse().unwrap();
    let ask = |path: &str, head: &str| talk(port, format!("GET {path} HTTP/1.1\r\nHost: {host}\r\n{head}Connection: close\r\n\r\n").as_bytes());
    for (path, head) in [("/", ""), ("/?wrong", ""), ("/x?y", "Cookie: fire-key=1\r\n"), (&*format!("/x?{key}"), "")] {
        let got = ask(path, head);
        assert!(got.contains("403") && !got.contains("secret"), "{got}");
    }
    let first = ask(&format!("/?{key}"), "");
    assert!(first.contains("303") && first.contains("HttpOnly") && !first.contains("secret"), "{first}");
    let cookie = first.split("set-cookie: ").nth(1).unwrap().split(';').next().unwrap();
    assert!(ask("/page", &format!("Cookie: a=b; {cookie}\r\n")).contains("secret /page"));
    std::fs::remove_dir_all(&dir).unwrap();
}
