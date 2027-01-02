//! HTTP: requests to websites, and a small web server. Everything is UTF-8 text.

use crate::bytes;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, Sender};
use std::sync::Arc;
use std::time::Duration;

pub type Headers = Vec<(String, String)>;

pub struct Request {
    pub method: String,
    pub url: String,
    pub headers: Headers,
    pub body: String,
}

#[derive(Default)]
pub struct Response {
    pub status: i64,
    pub headers: Headers,
    pub body: String,
    /// Sent in place of `body`. `check` fills it in for pictures and other files.
    pub bytes: Option<Vec<u8>>,
}

/// The largest answer that is read from a website.
const MAX_ANSWER: u64 = 100 << 20;
const NOT_TEXT: &str = "the answer isn't text";

/// One value for each header, as Fire has them in a map.
fn join_headers(all: impl Iterator<Item = (String, String)>) -> Headers {
    let mut out: Headers = Vec::new();
    for (name, value) in all {
        match out.iter_mut().find(|(n, _)| *n == name) {
            Some((_, v)) => {
                v.push_str(if name == "cookie" { "; " } else { ", " });
                v.push_str(&value);
            }
            None => out.push((name, value)),
        }
    }
    out
}

// ---- client ----

pub fn agent() -> ureq::Agent {
    use ureq::tls::{RootCerts, TlsConfig, TlsProvider};
    // The computer's own certificates, and on Windows also its own encryption. Elsewhere that would
    // be OpenSSL, which isn't there on every computer or has another version.
    let tls = TlsConfig::builder().root_certs(RootCerts::PlatformVerifier);
    #[cfg(windows)]
    let tls = tls.provider(TlsProvider::NativeTls).build();
    #[cfg(not(windows))]
    let tls = tls
        .provider(TlsProvider::Rustls)
        .unversioned_rustls_crypto_provider(std::sync::Arc::new(rustls::crypto::aws_lc_rs::default_provider()))
        .build();
    ureq::Agent::config_builder()
        .tls_config(tls)
        .http_status_as_error(false)
        .timeout_connect(Some(Duration::from_secs(30)))
        // AI models can take minutes to answer.
        .timeout_global(Some(Duration::from_secs(600)))
        .user_agent(concat!("fire/", env!("CARGO_PKG_VERSION")))
        .build()
        .into()
}

pub fn send(agent: &ureq::Agent, r: Request) -> Result<Response, String> {
    // What comes after `?` can be secret, so errors leave it out.
    let place = r.url.split(['?', '#']).next().unwrap_or("").to_string();
    let fail = |e: &dyn std::fmt::Display| format!("can't get {place}: {}", e.to_string().trim_end());
    if !r.url.starts_with("http://") && !r.url.starts_with("https://") {
        return Err(fail(&"the address must start with http:// or https://"));
    }
    let mut b = ureq::http::Request::builder().method(r.method.as_str()).uri(r.url.as_str());
    for (n, v) in &r.headers {
        b = b.header(n.as_str(), v.as_str());
    }
    let bodyless = r.body.is_empty() && matches!(r.method.as_str(), "GET" | "HEAD" | "DELETE" | "OPTIONS");
    let answer = match bodyless {
        true => agent.run(b.body(()).map_err(|e| fail(&e))?),
        false => agent.run(b.body(r.body).map_err(|e| fail(&e))?),
    };
    let mut answer = answer.map_err(|e| fail(&e))?;
    let text = |v: &ureq::http::HeaderValue| String::from_utf8_lossy(v.as_bytes()).into_owned();
    let headers = join_headers(answer.headers().iter().map(|(n, v)| (n.as_str().to_string(), text(v))));
    let bytes = answer.body_mut().with_config().limit(MAX_ANSWER).read_to_vec().map_err(|e| fail(&e))?;
    let body = String::from_utf8(bytes).map_err(|_| fail(&NOT_TEXT))?;
    Ok(Response { status: answer.status().as_u16() as i64, headers, body, bytes: None })
}

// ---- server ----

/// A request that waits for the program, and where to send the answer.
pub type Job = (Request, Sender<Response>);

const MAX_HEAD: u64 = 64 << 10;
const MAX_BODY: u64 = 16 << 20;
const MAX_CONNECTIONS: usize = 500;
const PATIENCE: Duration = Duration::from_secs(30);

/// Starts to listen on a free port, for a page that only this computer's own window should use.
/// Also returns the address, and the key that has to follow its `?` the first time.
pub fn listen_privately() -> Result<(Receiver<Job>, String, String), String> {
    let fail = |e: std::io::Error| format!("can't listen: {e}");
    let listener = TcpListener::bind("127.0.0.1:0").map_err(fail)?;
    let host = listener.local_addr().map_err(fail)?.to_string();
    let (jobs, out) = std::sync::mpsc::channel();
    let mut key = [0; 16];
    getrandom::fill(&mut key).map_err(|e| format!("can't make a key for the window: {e}"))?;
    let key: String = key.iter().map(|b| format!("{b:02x}")).collect();
    let only = Private { host: host.clone(), key: key.clone() };
    accept(listener, jobs, Arc::default(), Some(only.into()));
    Ok((out, host, key))
}

/// A server for one window. Other programs and people on this computer can reach its address too,
/// but they don't know the key.
struct Private {
    host: String,
    key: String,
}

impl Private {
    /// The name of the cookie. Cookies don't look at the port, so it is part of the name.
    fn cookie(&self) -> String {
        format!("fire-key-{}={}", self.host.rsplit(':').next().unwrap_or_default(), self.key)
    }

    /// What to say to a request that the program shouldn't get.
    fn refuses(&self, r: &Request) -> Option<Response> {
        let no = Response { status: 403, body: "this page is private".to_string(), ..Default::default() };
        if is_foreign(r, &self.host) {
            return Some(no);
        }
        let (cookie, cookies) = (self.cookie(), r.headers.iter().find(|(n, _)| n == "cookie"));
        if cookies.is_some_and(|(_, all)| all.split(';').any(|c| c.trim() == cookie)) {
            return None;
        }
        if r.url != format!("/?{}", self.key) {
            return Some(no);
        }
        let headers = vec![
            ("location".to_string(), "/".to_string()),
            ("set-cookie".to_string(), format!("{cookie}; Path=/; HttpOnly; SameSite=Strict")),
        ];
        Some(Response { status: 303, headers, ..Default::default() })
    }
}

/// Starts to listen. Connections are read and written in the background, and their requests come
/// out one at a time.
pub fn listen(address: &str) -> Result<Receiver<Job>, String> {
    let fail = |e: std::io::Error| format!("can't listen on {address}: {e}");
    if !address.contains(':') {
        return Err(format!("can't listen on {address:?}: write it like \"localhost:8080\""));
    }
    // `localhost` can mean either of two addresses, and browsers try both.
    let listeners = match address.strip_prefix("localhost:") {
        Some(port) => {
            let first = TcpListener::bind(format!("127.0.0.1:{port}")).map_err(fail)?;
            std::iter::once(first).chain(TcpListener::bind(format!("[::1]:{port}"))).collect()
        }
        None => vec![TcpListener::bind(address).map_err(fail)?],
    };
    let (jobs, out) = std::sync::mpsc::channel();
    let open = Arc::new(AtomicUsize::new(0));
    for l in listeners {
        accept(l, jobs.clone(), open.clone(), None);
    }
    Ok(out)
}

/// Accepts connections in the background. `open` counts them.
fn accept(l: TcpListener, jobs: Sender<Job>, open: Arc<AtomicUsize>, only: Option<Arc<Private>>) {
    std::thread::spawn(move || {
        for stream in l.incoming() {
            let Ok(stream) = stream else {
                // For example too many open files. Trying again at once wouldn't help.
                std::thread::sleep(Duration::from_millis(50));
                continue;
            };
            if open.fetch_add(1, Ordering::Relaxed) >= MAX_CONNECTIONS {
                open.fetch_sub(1, Ordering::Relaxed);
                continue;
            }
            let (jobs, done, only) = (jobs.clone(), open.clone(), only.clone());
            let started = std::thread::Builder::new().spawn(move || {
                let _ = connection(stream, jobs, only.as_deref());
                done.fetch_sub(1, Ordering::Relaxed);
            });
            if started.is_err() {
                open.fetch_sub(1, Ordering::Relaxed);
            }
        }
    });
}

/// Why a request can't be read: the connection ended, or the client made a mistake.
enum Bad {
    Gone,
    Fault(i64, &'static str),
}

impl From<std::io::Error> for Bad {
    fn from(_: std::io::Error) -> Bad {
        Bad::Gone
    }
}

/// Whether another website sent this request, or one that gave its own name to this computer.
fn is_foreign(r: &Request, host: &str) -> bool {
    let get = |name: &str| r.headers.iter().find(|(n, _)| n == name).map(|(_, v)| v.as_str());
    get("host") != Some(host) || get("origin").is_some_and(|o| o.strip_prefix("http://") != Some(host))
}

/// With `only`, requests must come from its window.
fn connection(mut stream: TcpStream, jobs: Sender<Job>, only: Option<&Private>) -> std::io::Result<()> {
    stream.set_read_timeout(Some(PATIENCE))?;
    stream.set_write_timeout(Some(PATIENCE))?;
    stream.set_nodelay(true)?;
    let mut input = BufReader::new(stream.try_clone()?);
    loop {
        let (mut request, keep) = match read_request(&mut input, &mut stream) {
            Ok(r) => r,
            Err(Bad::Gone) => return Ok(()),
            Err(Bad::Fault(status, why)) => {
                let r = Response { status, body: why.to_string(), ..Default::default() };
                stream.write_all(&encode(&r, false, false))?;
                // Closing with unread data would throw the answer away, so read a little of it.
                stream.shutdown(std::net::Shutdown::Write)?;
                std::io::copy(&mut input.take(1 << 20), &mut std::io::sink())?;
                return Ok(());
            }
        };
        if let Some(r) = only.and_then(|o| o.refuses(&request)) {
            return stream.write_all(&encode(&r, false, false));
        }
        // `HEAD` asks for the answer to `GET` without its body.
        let head = request.method == "HEAD";
        if head {
            request.method = "GET".to_string();
        }
        let (answer, wait) = std::sync::mpsc::channel();
        if jobs.send((request, answer)).is_err() {
            return Ok(());
        }
        let Ok(r) = wait.recv() else { return Ok(()) };
        stream.write_all(&encode(&r, head, keep))?;
        if !keep {
            return Ok(());
        }
    }
}

fn read_line(input: &mut impl BufRead, left: &mut u64) -> Result<String, Bad> {
    let mut line = Vec::new();
    input.take(*left).read_until(b'\n', &mut line)?;
    *left -= line.len() as u64;
    if line.pop() != Some(b'\n') {
        return Err(if *left == 0 { Bad::Fault(431, "the headers are too long") } else { Bad::Gone });
    }
    if line.last() == Some(&b'\r') {
        line.pop();
    }
    Ok(String::from_utf8_lossy(&line).into_owned())
}

/// The next request, and whether the connection stays open after it.
fn read_request(input: &mut impl BufRead, output: &mut impl Write) -> Result<(Request, bool), Bad> {
    let mut left = MAX_HEAD;
    let mut line = read_line(input, &mut left)?;
    while line.is_empty() {
        line = read_line(input, &mut left)?;
    }
    let parts: Vec<&str> = line.split(' ').collect();
    let [method, url, version @ ("HTTP/1.1" | "HTTP/1.0")] = parts[..] else {
        return Err(Bad::Fault(400, "this isn't an HTTP request"));
    };
    let (method, url, new) = (method.to_string(), url.to_string(), version == "HTTP/1.1");
    let mut all = Vec::new();
    loop {
        let line = read_line(input, &mut left)?;
        if line.is_empty() {
            break;
        }
        match line.split_once(':') {
            Some((n, v)) if !n.is_empty() && !n.contains([' ', '\t']) => {
                all.push((n.to_ascii_lowercase(), v.trim().to_string()));
            }
            _ => return Err(Bad::Fault(400, "a header is wrong")),
        }
    }
    let count = |name: &str| all.iter().filter(|(n, _)| n == name).count();
    // Two different ideas of where a request ends would let one hide inside another.
    if count("content-length") + count("transfer-encoding") > 1 {
        return Err(Bad::Fault(400, "the length of the body isn't clear"));
    }
    let headers = join_headers(all.into_iter());
    let get = |name: &str| headers.iter().find(|(n, _)| n == name).map(|(_, v)| v.as_str());
    let keep = match get("connection").map(str::to_ascii_lowercase) {
        Some(c) if c.contains("close") => false,
        Some(c) if c.contains("keep-alive") => true,
        _ => new,
    };
    let too_long = Bad::Fault(413, "the body is too long");
    if get("expect").is_some_and(|e| e.eq_ignore_ascii_case("100-continue")) {
        output.write_all(b"HTTP/1.1 100 Continue\r\n\r\n")?;
    }
    let mut body = Vec::new();
    if let Some(coding) = get("transfer-encoding") {
        if !coding.eq_ignore_ascii_case("chunked") {
            return Err(Bad::Fault(501, "this transfer encoding isn't supported"));
        }
        loop {
            let line = read_line(input, &mut left)?;
            let size = line.split(';').next().unwrap_or("").trim();
            let hex = !size.is_empty() && size.bytes().all(|b| b.is_ascii_hexdigit());
            let Some(size) = hex.then(|| u64::from_str_radix(size, 16).ok()).flatten() else {
                return Err(Bad::Fault(400, "a chunk is wrong"));
            };
            if size == 0 {
                while !read_line(input, &mut left)?.is_empty() {}
                break;
            }
            if size > MAX_BODY - body.len() as u64 {
                return Err(too_long);
            }
            let start = body.len();
            body.resize(start + size as usize, 0);
            input.read_exact(&mut body[start..])?;
            // Each chunk has its own limit for the line before it.
            left = MAX_HEAD;
            if !read_line(input, &mut left)?.is_empty() {
                return Err(Bad::Fault(400, "a chunk is wrong"));
            }
        }
    } else if let Some(n) = get("content-length") {
        let plain = !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit());
        if !plain {
            return Err(Bad::Fault(400, "the length of the body is wrong"));
        }
        let n = n.parse().unwrap_or(u64::MAX);
        if n > MAX_BODY {
            return Err(too_long);
        }
        body.resize(n as usize, 0);
        input.read_exact(&mut body)?;
    }
    let body = String::from_utf8(body).map_err(|_| Bad::Fault(415, "the body must be UTF-8 text"))?;
    Ok((Request { method, url, headers, body }, keep))
}

/// The header of an answer whose body is Base64 for the bytes to send.
const CODED: &str = "content-transfer-encoding";

/// Makes an answer ready, and says what is wrong with it, if anything. A line break in a header
/// would let text from a user add headers of its own.
pub fn check(r: &mut Response) -> Option<String> {
    if !(200..600).contains(&r.status) {
        return Some(format!("the status must be from 200 to 599, not {}", r.status));
    }
    let name_ok = |n: &str| !n.is_empty() && n.bytes().all(|b| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b));
    if let Some((n, _)) = r.headers.iter().find(|(n, v)| !name_ok(n) || v.chars().any(char::is_control)) {
        return Some(format!("the header {n:?} has characters that aren't allowed"));
    }
    if let Some(i) = r.headers.iter().position(|(n, v)| n.eq_ignore_ascii_case(CODED) && v == "base64") {
        r.headers.remove(i);
        r.bytes = bytes::from_base64(&r.body);
        if r.bytes.is_none() {
            return Some("the body isn't Base64".to_string());
        }
    }
    None
}

fn encode(r: &Response, head: bool, keep: bool) -> Vec<u8> {
    let reason = match r.status {
        200 => "OK",
        201 => "Created",
        204 => "No Content",
        301 => "Moved Permanently",
        302 => "Found",
        303 => "See Other",
        304 => "Not Modified",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        413 => "Content Too Large",
        500 => "Internal Server Error",
        _ => "",
    };
    let mut out = format!("HTTP/1.1 {} {reason}\r\n", r.status);
    let has = |name: &str| r.headers.iter().any(|(n, _)| n.eq_ignore_ascii_case(name));
    for (n, v) in &r.headers {
        // These describe how the answer is sent, which is decided here.
        if !["content-length", "transfer-encoding", "connection"].contains(&n.to_ascii_lowercase().as_str()) {
            out.push_str(&format!("{n}: {v}\r\n"));
        }
    }
    let body = r.bytes.as_deref().unwrap_or(r.body.as_bytes());
    let empty = matches!(r.status, 204 | 304);
    if !has("content-type") && !empty {
        out.push_str("content-type: text/plain; charset=utf-8\r\n");
    }
    if !empty {
        out.push_str(&format!("content-length: {}\r\n", body.len()));
    }
    out.push_str(if keep { "connection: keep-alive\r\n\r\n" } else { "connection: close\r\n\r\n" });
    let mut out = out.into_bytes();
    if !head && !empty {
        out.extend(body);
    }
    out
}

// ---- addresses ----

pub fn url_encode(text: &str) -> String {
    let mut out = String::new();
    for b in text.bytes() {
        match b {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(b as char),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

/// Leaves a `%` alone that isn't followed by two digits.
pub fn url_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let hex = |i: usize| bytes.get(i).and_then(|b| (*b as char).to_digit(16));
        match (bytes[i], hex(i + 1), hex(i + 2)) {
            (b'%', Some(a), Some(b)) => {
                out.push((a * 16 + b) as u8);
                i += 3;
                continue;
            }
            (b'+', ..) => out.push(b' '),
            (b, ..) => out.push(b),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}
