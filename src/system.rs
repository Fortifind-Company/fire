//! Files, folders, other programs and network connections, for the services `Fs`, `Process` and `Net`.

use std::collections::HashMap;
use std::ffi::OsString;
use std::io::{ErrorKind, Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

// ---- files ----

/// The names in a folder.
pub fn list(path: &str) -> Option<Vec<String>> {
    // An empty path means the current folder, as it does in a path like `a.txt`.
    let path = if path.is_empty() { "." } else { path };
    let mut out = Vec::new();
    for entry in std::fs::read_dir(path).ok()? {
        out.push(entry.ok()?.file_name().to_string_lossy().into_owned());
    }
    out.sort();
    Some(out)
}

pub struct Info {
    pub is_folder: bool,
    pub is_link: bool,
    pub size: i64,
    pub changed_ms: i64,
}

pub fn info(path: &str) -> Option<Info> {
    let own = std::fs::symlink_metadata(path).ok()?;
    let real = std::fs::metadata(path).ok()?;
    let since = real.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok());
    Some(Info {
        is_folder: real.is_dir(),
        is_link: own.is_symlink(),
        size: if real.is_dir() { 0 } else { real.len() as i64 },
        changed_ms: since.map_or(0, |t| t.as_millis() as i64),
    })
}

pub fn append(path: &str, text: &str) -> bool {
    let file = std::fs::OpenOptions::new().create(true).append(true).open(path);
    file.and_then(|mut f| f.write_all(text.as_bytes())).is_ok()
}

fn is_free(path: &str) -> bool {
    std::fs::symlink_metadata(path).is_err_and(|e| e.kind() == ErrorKind::NotFound)
}

/// Never replaces anything, because that couldn't be undone.
pub fn rename(from: &str, to: &str) -> bool {
    if !is_free(to) {
        return false;
    }
    match std::fs::rename(from, to) {
        // Another disk needs a copy.
        Err(e) if e.kind() == ErrorKind::CrossesDevices && Path::new(from).is_file() => {
            copy(from, to) && std::fs::remove_file(from).is_ok()
        }
        r => r.is_ok(),
    }
}

pub fn copy(from: &str, to: &str) -> bool {
    is_free(to) && std::fs::copy(from, to).is_ok()
}

/// A file, or a folder without anything in it.
pub fn remove(path: &str) -> bool {
    std::fs::remove_file(path).is_ok() || std::fs::remove_dir(path).is_ok()
}

// ---- programs ----

pub struct Output {
    pub code: i64,
    pub out: String,
    pub err: String,
}

/// Runs a program until it ends. An empty folder means the current one.
pub fn run(folder: &str, program: &str, args: &[String], input: &str) -> Result<Output, String> {
    let start = |name: OsString| {
        let mut c = Command::new(name);
        c.args(args).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
        if !folder.is_empty() {
            c.current_dir(folder);
        }
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            c.creation_flags(CREATE_NO_WINDOW);
        }
        c.spawn()
    };
    if !folder.is_empty() && !Path::new(folder).is_dir() {
        return Err(format!("can't run {program}: there's no folder {folder}"));
    }
    let mut child = start(program.into());
    // Tools like `npm` are scripts on Windows, which are only found by their full name.
    if cfg!(windows) && child.as_ref().is_err_and(|e| e.kind() == ErrorKind::NotFound) {
        child = start(format!("{program}.cmd").into()).or(child);
    }
    let mut child = child.map_err(|e| match e.kind() {
        ErrorKind::NotFound => format!("can't run {program}: there's no such program"),
        _ => format!("can't run {program}: {e}"),
    })?;
    let mut stdin = child.stdin.take().expect("it is piped");
    let input = input.as_bytes().to_vec();
    // Both sides could wait for each other if this didn't happen at the same time.
    let writer = std::thread::spawn(move || drop(stdin.write_all(&input)));
    let done = child.wait_with_output().map_err(|e| format!("can't run {program}: {e}"))?;
    let _ = writer.join();
    let text = |b: Vec<u8>| String::from_utf8_lossy(&b).into_owned();
    Ok(Output { code: done.status.code().unwrap_or(-1) as i64, out: text(done.stdout), err: text(done.stderr) })
}

// ---- connections ----

/// Open connections, by the number that the program knows.
#[derive(Default)]
pub struct Connections {
    open: HashMap<i64, TcpStream>,
    last: i64,
}

fn reason(e: &std::io::Error) -> String {
    match e.kind() {
        ErrorKind::TimedOut | ErrorKind::WouldBlock => "no answer in time".to_string(),
        ErrorKind::ConnectionRefused => "nothing listens there".to_string(),
        ErrorKind::ConnectionReset | ErrorKind::ConnectionAborted | ErrorKind::BrokenPipe => {
            "the other side closed the connection".to_string()
        }
        _ => e.to_string(),
    }
}

fn wait(ms: i64) -> Duration {
    // Zero isn't allowed as a time limit.
    Duration::from_millis(ms.max(1) as u64)
}

pub fn lookup(name: &str) -> Result<Vec<String>, String> {
    let found = (name, 0).to_socket_addrs().map_err(|_| format!("can't find {name}"))?;
    let mut out: Vec<String> = Vec::new();
    for a in found.map(|a| a.ip().to_string()) {
        if !out.contains(&a) {
            out.push(a);
        }
    }
    Ok(out)
}

impl Connections {
    pub fn connect(&mut self, host: &str, port: i64, ms: i64) -> Result<i64, String> {
        let fail = |why: String| format!("can't connect to {host}:{port}: {why}");
        let number = u16::try_from(port).ok().filter(|p| *p > 0);
        let Some(number) = number else { return Err(fail("a port is a number from 1 to 65535".to_string())) };
        let found = (host, number).to_socket_addrs().map_err(|_| fail("there's no such name".to_string()))?;
        let end = Instant::now() + wait(ms);
        let mut why = "there's no such name".to_string();
        for address in found {
            let left = end.saturating_duration_since(Instant::now()).max(Duration::from_millis(1));
            match TcpStream::connect_timeout(&address, left) {
                Ok(s) => {
                    let _ = s.set_nodelay(true);
                    self.last += 1;
                    self.open.insert(self.last, s);
                    return Ok(self.last);
                }
                Err(e) => why = reason(&e),
            }
        }
        Err(fail(why))
    }

    fn get(&self, id: i64) -> Result<&TcpStream, String> {
        self.open.get(&id).ok_or_else(|| "this connection is closed".to_string())
    }

    pub fn send(&self, id: i64, data: &[u8]) -> Result<(), String> {
        let mut s = self.get(id)?;
        s.set_write_timeout(Some(Duration::from_secs(30))).and_then(|_| s.write_all(data)).map_err(|e| reason(&e))
    }

    /// What has arrived, up to `max` bytes. Nothing means that the other side is done.
    pub fn receive(&self, id: i64, max: i64, ms: i64) -> Result<Vec<u8>, String> {
        let mut s = self.get(id)?;
        let mut b = vec![0; max.clamp(1, 1 << 24) as usize];
        let n = s.set_read_timeout(Some(wait(ms))).and_then(|_| s.read(&mut b)).map_err(|e| reason(&e))?;
        b.truncate(n);
        Ok(b)
    }

    pub fn close(&mut self, id: i64) {
        self.open.remove(&id);
    }
}
