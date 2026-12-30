//! Runs the real `fire` command on small programs.
#![allow(dead_code)]

use std::io::Write;
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};

static NEXT: AtomicUsize = AtomicUsize::new(0);

pub fn fire(args: &[&str], input: &str) -> Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_fire"))
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(input.as_bytes()).unwrap();
    child.wait_with_output().unwrap()
}

/// Exit success, stdout and stderr of `fire <cmd>` on a program.
pub fn on(cmd: &str, code: &str) -> (bool, String, String) {
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    let path = std::env::temp_dir().join(format!("fire-test-{}-{n}.fire", std::process::id()));
    std::fs::write(&path, code).unwrap();
    let o = fire(&[cmd, path.to_str().unwrap()], "");
    std::fs::remove_file(&path).unwrap();
    let text = |b: Vec<u8>| String::from_utf8(b).unwrap().replace("\r\n", "\n");
    (o.status.success(), text(o.stdout), text(o.stderr))
}

/// The body of `main` prints exactly these lines.
pub fn prints(body: &str, want: &str) {
    program(&format!("fn main() {{\n{body}\n}}"), want);
}

pub fn program(code: &str, want: &str) {
    let (ok, out, err) = on("run", code);
    assert!(ok, "{code}\n{err}");
    assert_eq!(out.trim_end(), want, "{code}");
}

/// Checking fails with this text.
pub fn rejects(code: &str, want: &str) {
    let (ok, out, err) = on("check", code);
    assert!(!ok && err.contains(want), "{code}\nwanted: {want}\ngot: {out}{err}");
    assert!(!err.contains("panicked"), "{err}");
}

/// `main` passes the checker, then stops with this text.
pub fn stops(body: &str, want: &str) {
    let code = format!("fn main() {{\n{body}\n}}");
    let (ok, _, err) = on("check", &code);
    assert!(ok, "{code}\n{err}");
    let (ok, _, err) = on("run", &code);
    assert!(!ok && err.contains(want), "{code}\nwanted: {want}\ngot: {err}");
    assert!(!err.contains("panicked"), "{err}");
}
