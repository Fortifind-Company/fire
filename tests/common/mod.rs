//! Runs the real `fire` command on small programs.
#![allow(dead_code)]

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};
use std::time::Duration;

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

/// A program that is stopped at the end of the test.
pub struct Running(pub Child);

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// A port for a server that starts soon. Windows gives out ports from 49152 by itself, so one from there
/// could go to another test before the server has it.
pub fn free_port() -> u16 {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    loop {
        // Processes of Windows have every fourth number.
        let own = std::process::id() / if cfg!(windows) { 4 } else { 1 };
        // Far enough from those of the next process, which may run at the same time.
        let n = own.wrapping_mul(64) + NEXT.fetch_add(1, Ordering::Relaxed);
        // Linux does the same from 32768 on.
        let port = 10_000 + (n % if cfg!(windows) { 32_000 } else { 22_000 }) as u16;
        if TcpListener::bind(("127.0.0.1", port)).is_ok() {
            return port;
        }
    }
}

/// A place for the files of one test.
pub fn folder(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("fire-test-{}-{name}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// Runs a server until the result is dropped. The program gets its address as an argument.
pub fn start_server(dir: &Path, code: &str) -> (Running, u16) {
    start_server_with(dir, code, &[])
}

pub fn start_server_with(dir: &Path, code: &str, more: &[&str]) -> (Running, u16) {
    let port = free_port();
    let file = dir.join("server.fire");
    std::fs::write(&file, code).unwrap();
    let child = Command::new(env!("CARGO_BIN_EXE_fire"))
        .args(["run", file.to_str().unwrap(), &format!("127.0.0.1:{port}")])
        .args(more)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let running = Running(child);
    for _ in 0..200 {
        // Another test that looks for a free port can have this one for a moment.
        let answers = || TcpStream::connect(("127.0.0.1", port)).is_ok();
        if answers() && { std::thread::sleep(Duration::from_millis(20)); answers() } {
            return (running, port);
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    panic!("the server didn't start");
}

/// Everything the server says to these bytes.
pub fn talk(port: u16, bytes: &[u8]) -> String {
    let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
    // The server may close the connection before it has read everything.
    let _ = s.write_all(bytes);
    let mut out = Vec::new();
    let _ = s.read_to_end(&mut out);
    String::from_utf8_lossy(&out).into_owned()
}
