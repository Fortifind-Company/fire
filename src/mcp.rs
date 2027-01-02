//! `fire mcp`: lets AI apps check, run and test Fire code, through the Model Context Protocol.
//!
//! Messages are lines of JSON on the standard input and output. Clients from before 2026-07-28 start
//! with `initialize`; newer ones say their version in every request. Both work.
//!
//! The code comes from an AI, so each job runs in a process of its own (`fire mcp-job`) with limits,
//! and only with the services the person allowed.

use crate::check::{ALWAYS_SAFE, LIBRARIES, REAL_NAMES};
use crate::files::Files;
use crate::json::{parse, quote, Json};
use std::collections::HashMap;
use std::io::{BufRead, IsTerminal, Read, Write};
use std::process::{Child, Command, ExitCode, Stdio};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const VERSION: &str = "2026-07-28";
const OLDER: [&str; 4] = ["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];
const TOOLS: &str = include_str!("tools.json");
const INSTRUCTIONS: &str = "Fire is a small, fast programming language. Call fire_guide before writing Fire code \
    (two pages; its topics tell more), then fire_check, fire_test or fire_run to try the code. \
    Errors say what to write instead.";

const MAX_JOBS: usize = 8;
const MAX_OUTPUT: usize = 100_000;
#[cfg(any(windows, target_os = "linux"))]
const MAX_MEMORY: usize = 1 << 30;
/// Rust says this when there is no memory left.
const NO_MEMORY: &str = "memory allocation of";
const TIME_LIMIT: i64 = 10;
/// How a job ends when it was stopped at its time limit.
const TOO_SLOW: u8 = 3;

/// A JSON-RPC error: code, message and more data as JSON.
struct Fault(i32, String, Option<String>);

fn bad(message: impl Into<String>) -> Fault {
    Fault(-32602, message.into(), None)
}

#[derive(Default)]
struct Server {
    /// Services the person allowed, as in `--allow Fs,Http`.
    allow: String,
    /// Running jobs by the id of their request, which is JSON.
    jobs: Mutex<HashMap<String, Arc<Mutex<Child>>>>,
}

fn server_info() -> String {
    format!(r#"{{"name":"fire","title":"Fire","version":"{}"}}"#, env!("CARGO_PKG_VERSION"))
}

fn send(message: String) {
    let mut out = std::io::stdout().lock();
    let _ = writeln!(out, "{message}").and_then(|_| out.flush());
}

fn answer(id: Option<&str>, result: Result<String, Fault>) {
    let id = id.map(|i| format!(r#""id":{i},"#)).unwrap_or_default();
    send(match result {
        Ok(r) => format!(r#"{{"jsonrpc":"2.0",{id}"result":{r}}}"#),
        Err(Fault(code, message, data)) => {
            let data = data.map(|d| format!(r#","data":{d}"#)).unwrap_or_default();
            format!(r#"{{"jsonrpc":"2.0",{id}"error":{{"code":{code},"message":{}{data}}}}}"#, quote(&message))
        }
    });
}

/// How to connect, for a person who started `fire mcp` by hand.
fn explain() {
    let exe = std::env::current_exe().map_or("fire".to_string(), |p| p.display().to_string());
    println!(
        "`fire mcp` lets AI apps learn, check, run and test Fire code. The app starts it, not you.

Claude Code:
  claude mcp add fire -- \"{exe}\" mcp

Codex:
  codex mcp add fire -- \"{exe}\" mcp

Gemini CLI:
  gemini mcp add fire \"{exe}\" mcp

Claude Desktop, Cursor, LM Studio and most others, in their file for MCP servers:
  {{ \"mcpServers\": {{ \"fire\": {{ \"command\": {}, \"args\": [\"mcp\"] }} }} }}

An AI that can only run commands: tell it to start with `fire guide`.

Programs from the AI can't use your files, the web or your environment variables.
To let them, end the command with `--allow` and any of these: --allow Fs,Http,Env",
        quote(&exe)
    );
}

pub fn serve(args: &[&str]) -> ExitCode {
    let allow = match args {
        [] => String::new(),
        ["--allow", list] => list.to_string(),
        _ => {
            eprintln!("error: write `fire mcp`, or `fire mcp --allow Fs,Http,Env`");
            return ExitCode::from(2);
        }
    };
    if let Err(name) = allowed(&allow) {
        eprintln!("error: `{name}` isn't a service that can be allowed\n  help: these are: Fs, Env, Http, Server, Window, Process, Net, Desktop, and C for libraries in other languages");
        return ExitCode::from(2);
    }
    if std::io::stdin().is_terminal() {
        explain();
        return ExitCode::SUCCESS;
    }
    let server = Arc::new(Server { allow, ..Default::default() });
    let mut old = false;
    let mut input = std::io::stdin().lock();
    let mut line = Vec::new();
    while matches!(input.read_until(b'\n', &mut line), Ok(n) if n > 0) {
        let text = String::from_utf8_lossy(&std::mem::take(&mut line)).into_owned();
        if !text.trim().is_empty() {
            server.message(&text, &mut old);
        }
    }
    // The app closed the connection.
    for job in server.jobs.lock().expect("no panics").values() {
        let _ = job.lock().expect("no panics").kill();
    }
    ExitCode::SUCCESS
}

impl Server {
    fn message(self: &Arc<Self>, text: &str, old: &mut bool) {
        let message = match parse(text) {
            Ok(m @ Json::Map(_)) => m,
            Ok(_) => return answer(None, Err(Fault(-32600, "a message must be an object".into(), None))),
            Err(e) => return answer(None, Err(Fault(-32700, e, None))),
        };
        let method = message.get("method").and_then(Json::str);
        let params = message.get("params");
        let id = match message.get("id") {
            None => {
                if method == Some("notifications/cancelled") {
                    self.cancel(params);
                }
                return;
            }
            Some(id @ (Json::Int(_) | Json::Str(_))) => id.show(),
            Some(_) => return answer(None, Err(Fault(-32600, "`id` must be a string or an integer".into(), None))),
        };
        let Some(method) = method else {
            return answer(Some(&id), Err(Fault(-32600, "`method` is missing".into(), None)));
        };
        if method == "initialize" {
            *old = true;
            return answer(Some(&id), Ok(initialize(params)));
        }
        let meta = params.and_then(|p| p.get("_meta"));
        let meta = |name: &str| meta.and_then(|m| m.get(&format!("io.modelcontextprotocol/{name}")));
        let new = match meta("protocolVersion").map(|v| v.str().unwrap_or_default()) {
            Some(VERSION) if meta("clientCapabilities").is_none() => {
                return answer(Some(&id), Err(bad("`io.modelcontextprotocol/clientCapabilities` is missing in `_meta`")))
            }
            Some(VERSION) => true,
            Some(v) => {
                let versions: Vec<String> = std::iter::once(VERSION).chain(OLDER).map(quote).collect();
                let data = format!(r#"{{"supported":[{}],"requested":{}}}"#, versions.join(","), quote(v));
                return answer(Some(&id), Err(Fault(-32022, "Unsupported protocol version".into(), Some(data))));
            }
            None if *old || method == "ping" => false,
            None => {
                return answer(Some(&id), Err(bad("`io.modelcontextprotocol/protocolVersion` is missing in `_meta`")))
            }
        };
        // What newer versions want in every result, and in those that can be kept.
        let extra = if new {
            format!(r#""resultType":"complete","_meta":{{"io.modelcontextprotocol/serverInfo":{}}},"#, server_info())
        } else {
            String::new()
        };
        let keep = if new { r#","ttlMs":3600000,"cacheScope":"public""# } else { "" };
        let result = match method {
            "ping" => Ok(format!("{{{}}}", extra.trim_end_matches(','))),
            "server/discover" if new => Ok(format!(
                r#"{{{extra}"supportedVersions":["{VERSION}"],"capabilities":{{"tools":{{}}}},"instructions":{}{keep}}}"#,
                quote(INSTRUCTIONS)
            )),
            "tools/list" => {
                Ok(format!(r#"{{{extra}"tools":{}{keep}}}"#, parse(TOOLS).expect("the tools are JSON").show()))
            }
            "tools/call" => match self.call(&id, params) {
                Ok(Call::Done(text, ok)) => Ok(tool_result(&extra, &text, ok)),
                Ok(Call::Started(job)) => {
                    let server = self.clone();
                    std::thread::spawn(move || {
                        let (text, ok) = finish(&job);
                        // A canceled request gets no answer.
                        if server.jobs.lock().expect("no panics").remove(&id).is_some() {
                            answer(Some(&id), Ok(tool_result(&extra, &text, ok)));
                        }
                    });
                    return;
                }
                Err(f) => Err(f),
            },
            _ => Err(Fault(-32601, format!("Method not found: {method}"), None)),
        };
        answer(Some(&id), result);
    }

    fn cancel(&self, params: Option<&Json>) {
        let Some(id) = params.and_then(|p| p.get("requestId")) else { return };
        if let Some(job) = self.jobs.lock().expect("no panics").remove(&id.show()) {
            let _ = job.lock().expect("no panics").kill();
        }
    }

    fn call(&self, id: &str, params: Option<&Json>) -> Result<Call, Fault> {
        let name = params.and_then(|p| p.get("name")).and_then(Json::str).ok_or(bad("the name of the tool is missing"))?;
        let what = match name {
            "fire_guide" => {
                let topic = params.and_then(|p| p.get("arguments")).and_then(|a| a.get("topic")).and_then(Json::str);
                let (text, found) = crate::guide::about(topic.unwrap_or_default());
                return Ok(Call::Done(text, found));
            }
            "fire_check" => "check",
            "fire_run" => "run",
            "fire_test" => "test",
            _ => return Err(bad(format!("Unknown tool: {name}"))),
        };
        let none = Json::Map(vec![]);
        let args = params.and_then(|p| p.get("arguments")).unwrap_or(&none);
        let wrong = |what: &str| Ok(Call::Done(format!("error: {what}"), false));
        let text = |name: &str| match args.get(name) {
            None | Some(Json::Null) => Ok(None),
            Some(v) => v.str().map(Some).ok_or(name.to_string()),
        };
        let (code, input, filter) = match (text("code"), text("input"), text("filter")) {
            (Ok(Some(c)), Ok(i), Ok(f)) => (c, i.unwrap_or(""), f.unwrap_or("")),
            (Ok(None), ..) => return wrong("`code` is missing"),
            (Err(n), ..) | (_, Err(n), _) | (.., Err(n)) => return wrong(&format!("`{n}` must be a string")),
        };
        let seconds = match args.get("seconds") {
            None | Some(Json::Null) => TIME_LIMIT,
            Some(Json::Int(n @ 1..=60)) => *n,
            Some(_) => return wrong("`seconds` must be a whole number from 1 to 60"),
        };
        let files = match args.get("files") {
            None | Some(Json::Null) => &none,
            Some(m @ Json::Map(fs)) if fs.iter().all(|(_, t)| t.str().is_some()) => m,
            Some(_) => return wrong("`files` must be an object from names to texts"),
        };
        let mut jobs = self.jobs.lock().expect("no panics");
        if jobs.len() >= MAX_JOBS {
            return wrong("too many programs are running; try again when one has ended");
        }
        if jobs.contains_key(id) {
            return Err(Fault(-32600, "this `id` is in use".into(), None));
        }
        // The first line is for `job`, the rest is the input of the program.
        let first = format!(
            r#"{{"do":"{what}","code":{},"files":{},"filter":{},"seconds":{seconds},"allow":{}}}"#,
            quote(code),
            files.show(),
            quote(filter),
            quote(&self.allow)
        );
        let start = || -> std::io::Result<Child> {
            Command::new(std::env::current_exe()?)
                .arg("mcp-job")
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
        };
        let mut child = start().map_err(|e| Fault(-32603, format!("can't start the program: {e}"), None))?;
        let mut stdin = child.stdin.take().expect("it is piped");
        let input = format!("{first}\n{input}");
        // The program may never read it, so this can't wait for that.
        std::thread::spawn(move || stdin.write_all(input.as_bytes()));
        let child = Arc::new(Mutex::new(child));
        jobs.insert(id.to_string(), child.clone());
        Ok(Call::Started(child))
    }
}

enum Call {
    /// A text for the AI, and whether it went well.
    Done(String, bool),
    Started(Arc<Mutex<Child>>),
}

fn tool_result(extra: &str, text: &str, ok: bool) -> String {
    format!(r#"{{{extra}"content":[{{"type":"text","text":{}}}],"isError":{}}}"#, quote(text), !ok)
}

fn initialize(params: Option<&Json>) -> String {
    let wanted = params.and_then(|p| p.get("protocolVersion")).and_then(Json::str);
    let version = OLDER.into_iter().find(|v| Some(*v) == wanted).unwrap_or(OLDER[0]);
    format!(
        r#"{{"protocolVersion":"{version}","capabilities":{{"tools":{{}}}},"serverInfo":{},"instructions":{}}}"#,
        server_info(),
        quote(INSTRUCTIONS)
    )
}

/// Waits for a job. Returns what it wrote and whether it went well.
fn finish(job: &Mutex<Child>) -> (String, bool) {
    let (out, err) = {
        let mut child = job.lock().expect("no panics");
        (child.stdout.take().expect("it is piped"), child.stderr.take().expect("it is piped"))
    };
    // At the limit this stops the job, so that the other end of the pipe isn't stuck.
    let read = |mut from: Box<dyn Read + Send>| {
        let mut all = Vec::new();
        let _ = from.by_ref().take(MAX_OUTPUT as u64 + 1).read_to_end(&mut all);
        let long = all.len() > MAX_OUTPUT;
        if long {
            all.truncate(MAX_OUTPUT);
            let _ = job.lock().expect("no panics").kill();
        }
        (String::from_utf8_lossy(&all).into_owned(), long)
    };
    let ((mut text, long), (err, long_err)) = std::thread::scope(|s| {
        let err = s.spawn(|| read(Box::new(err)));
        (read(Box::new(out)), err.join().expect("no panics"))
    });
    // Both pipes are closed, so it has ended.
    let status = job.lock().expect("no panics").wait();
    let ok = status.is_ok_and(|s| s.success());
    let no_memory = err.contains(NO_MEMORY);
    if !err.is_empty() && !no_memory {
        if !text.is_empty() && !text.ends_with('\n') {
            text.push('\n');
        }
        text.push_str(&err);
    }
    if long || long_err {
        text.push_str("\nerror: stopped, because it wrote more than 100 KB");
    } else if no_memory {
        text.push_str("error: stopped, because it used more than 1 GB of memory");
    } else if text.is_empty() {
        text = if ok { "(no output)" } else { "error: the program stopped unexpectedly" }.to_string();
    }
    (text, ok)
}

/// The services in a list like `Fs,Http` and those that are always safe, one bit each.
fn allowed(list: &str) -> Result<u32, String> {
    let mut bits = ALWAYS_SAFE;
    for name in list.split(',').map(str::trim).filter(|n| !n.is_empty()) {
        bits |= match name {
            "C" => LIBRARIES,
            _ => 1 << REAL_NAMES.iter().position(|n| *n == name).ok_or(name)?,
        };
    }
    Ok(bits)
}

/// Runs one job from `fire mcp`, described in the first line of the input.
pub fn job() -> ExitCode {
    let mut line = String::new();
    let _ = std::io::stdin().lock().read_line(&mut line);
    let Ok(job) = parse(&line) else {
        eprintln!("error: `fire mcp-job` is only for `fire mcp`");
        return ExitCode::from(2);
    };
    let text = |name: &str| job.get(name).and_then(Json::str).unwrap_or_default();
    limit_memory();
    let seconds = job.get("seconds").map_or(TIME_LIMIT, |s| if let Json::Int(n) = s { *n } else { TIME_LIMIT });
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(seconds as u64));
        eprintln!("error: stopped, because it was still running after {seconds} s");
        std::process::exit(TOO_SLOW.into());
    });
    let mut files = HashMap::new();
    if let Some(Json::Map(fs)) = job.get("files") {
        files.extend(fs.iter().map(|(n, t)| (n.clone(), t.str().unwrap_or_default().to_string())));
    }
    let main = "main.fire";
    files.insert(main.to_string(), text("code").to_string());
    let files = Files::given(files);
    let ok = match text("do") {
        "run" => crate::run(&files, main, &[], allowed(text("allow")).unwrap_or(ALWAYS_SAFE)),
        "test" => crate::test(&files, main, text("filter"), allowed(text("allow")).unwrap_or(0) & LIBRARIES),
        _ => crate::check(&files, main),
    };
    if ok {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

/// Makes this process fail when it asks for too much memory, instead of slowing down the computer.
fn limit_memory() {
    // The limits of Linux count memory that is only reserved, such as the large stacks here. So
    // this looks at what is really used, often enough that not much more can come together.
    #[cfg(target_os = "linux")]
    std::thread::spawn(|| {
        let page = unsafe { libc::sysconf(libc::_SC_PAGESIZE) }.max(1) as usize;
        let used = || std::fs::read_to_string("/proc/self/statm").ok()?.split(' ').nth(1)?.parse::<usize>().ok();
        while used().is_some_and(|pages| pages * page <= MAX_MEMORY) {
            std::thread::sleep(Duration::from_millis(10));
        }
        if used().is_some() {
            eprintln!("{NO_MEMORY} more than 1 GB failed");
            std::process::exit(TOO_SLOW.into());
        }
    });
    #[cfg(windows)]
    {
        use std::ffi::c_void;
        // JOBOBJECT_EXTENDED_LIMIT_INFORMATION, where only two fields are set.
        #[repr(C)]
        #[derive(Default)]
        struct Limits {
            times: [i64; 2],
            flags: u32,
            sizes: [usize; 2],
            processes: u32,
            affinity: usize,
            classes: [u32; 2],
            io: [u64; 6],
            process_memory: usize,
            rest: [usize; 3],
        }
        const EXTENDED_LIMITS: i32 = 9;
        const LIMIT_PROCESS_MEMORY: u32 = 0x100;
        #[link(name = "kernel32")]
        extern "system" {
            fn CreateJobObjectW(security: *const c_void, name: *const u16) -> *mut c_void;
            fn SetInformationJobObject(job: *mut c_void, class: i32, info: *const c_void, size: u32) -> i32;
            fn AssignProcessToJobObject(job: *mut c_void, process: *mut c_void) -> i32;
            fn GetCurrentProcess() -> *mut c_void;
        }
        let limits = Limits { flags: LIMIT_PROCESS_MEMORY, process_memory: MAX_MEMORY, ..Default::default() };
        let size = std::mem::size_of::<Limits>() as u32;
        unsafe {
            let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
            SetInformationJobObject(job, EXTENDED_LIMITS, (&raw const limits).cast(), size);
            AssignProcessToJobObject(job, GetCurrentProcess());
        }
    }
}
