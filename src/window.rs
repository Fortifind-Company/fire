//! Shows a page of this program in a window of its own, without tabs or an address bar. Edge or
//! Chrome draws it: every Windows computer has Edge.

use std::fs::File;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};

pub struct Window {
    /// Ends when the window is closed. `None` for a tab in a normal browser.
    browser: Option<Child>,
    /// Keeps other programs away from the browser's folder.
    _lock: Option<File>,
}

impl Window {
    pub fn is_closed(&mut self) -> bool {
        self.browser.as_mut().is_some_and(|b| !matches!(b.try_wait(), Ok(None)))
    }
}

impl Drop for Window {
    fn drop(&mut self) {
        if let Some(b) = &mut self.browser {
            let _ = b.kill();
            let _ = b.wait();
        }
    }
}

/// Browsers that can show a page without anything around it.
fn browsers() -> Vec<PathBuf> {
    if let Some(own) = std::env::var_os("FIRE_BROWSER").filter(|b| !b.is_empty()) {
        return vec![own.into()];
    }
    let mut out = Vec::new();
    if cfg!(windows) {
        for name in ["Microsoft\\Edge\\Application\\msedge.exe", "Google\\Chrome\\Application\\chrome.exe"] {
            let folders = ["ProgramFiles(x86)", "ProgramFiles", "LOCALAPPDATA"];
            out.extend(folders.iter().filter_map(std::env::var_os).map(|f| PathBuf::from(f).join(name)));
        }
        out.retain(|p| p.exists());
    } else if cfg!(target_os = "macos") {
        for name in ["Google Chrome", "Microsoft Edge", "Chromium"] {
            out.push(format!("/Applications/{name}.app/Contents/MacOS/{name}").into());
        }
        out.retain(|p| p.exists());
    } else {
        out.extend(["google-chrome", "chromium", "chromium-browser", "microsoft-edge"].map(PathBuf::from));
    }
    out
}

/// A folder for the browser that no other window uses now. With a shared one, the second program
/// would hand its page over to the first and couldn't tell when its window is closed.
fn folder() -> Option<(PathBuf, File)> {
    let base = match std::env::var_os("LOCALAPPDATA") {
        Some(local) => PathBuf::from(local).join("Fire"),
        None => PathBuf::from(std::env::var_os("HOME")?).join(".cache/fire"),
    };
    let all = base.join("windows");
    std::fs::create_dir_all(&all).ok()?;
    (1..100).find_map(|i| {
        let lock = File::create(all.join(format!("{i}.lock"))).ok()?;
        lock.try_lock().ok()?;
        Some((all.join(i.to_string()), lock))
    })
}

/// Shows an error in a small window, if this is an app without a console where nobody would see it.
pub fn show_error(text: &str) {
    #[cfg(windows)]
    {
        #[link(name = "kernel32")]
        extern "system" {
            fn GetConsoleWindow() -> *mut std::ffi::c_void;
        }
        #[link(name = "user32")]
        extern "system" {
            fn MessageBoxW(owner: *mut std::ffi::c_void, text: *const u16, title: *const u16, kind: u32) -> i32;
        }
        use std::io::IsTerminal;
        use std::os::windows::io::AsRawHandle;
        let hidden = std::io::stderr().as_raw_handle().is_null() && !std::io::stderr().is_terminal();
        if hidden && unsafe { GetConsoleWindow() }.is_null() {
            let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
            const ERROR_ICON: u32 = 0x10;
            unsafe { MessageBoxW(std::ptr::null_mut(), wide(text).as_ptr(), wide("Fire").as_ptr(), ERROR_ICON) };
        }
    }
    #[cfg(not(windows))]
    let _ = text;
}

fn quiet(command: &mut Command) -> std::io::Result<Child> {
    command.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn()
}

pub fn open(url: &str, width: i64, height: i64) -> Result<Window, String> {
    if let Some((folder, lock)) = folder() {
        for browser in browsers() {
            let started = quiet(
                Command::new(browser)
                    .arg(format!("--app={url}"))
                    .arg(format!("--user-data-dir={}", folder.display()))
                    .arg(format!("--window-size={width},{height}"))
                    .args(["--no-first-run", "--no-default-browser-check", "--disable-background-mode", "--disable-sync"]),
            );
            if let Ok(b) = started {
                return Ok(Window { browser: Some(b), _lock: Some(lock) });
            }
        }
    }
    match open_outside(url.as_ref()) {
        true => Ok(Window { browser: None, _lock: None }),
        false => Err("can't open a window: there is no browser".to_string()),
    }
}

/// Opens an address or a file with the program that is usual for it.
pub fn open_outside(address: &std::ffi::OsStr) -> bool {
    let (opener, args): (&str, &[&str]) = match std::env::consts::OS {
        "windows" => ("rundll32", &["url.dll,FileProtocolHandler"]),
        "macos" => ("open", &[]),
        _ => ("xdg-open", &[]),
    };
    let Ok(mut child) = quiet(Command::new(opener).args(args).arg(address)) else { return false };
    // Somebody has to take note of its end.
    std::thread::spawn(move || child.wait());
    true
}
