//! Real windows for desktop apps: `service Desktop`, which `import "desktop"` makes easy to use.
//!
//! The system's own web view draws the page: WebView2 on Windows, WebKitGTK on Linux. Menus,
//! dialogs, the tray and so on are the system's own too. All of that lives on one thread, and the
//! program asks it to do things with `on_its_thread`.

use crate::json::{self, Json};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

#[cfg(target_os = "linux")]
#[path = "linux.rs"]
mod system;
#[cfg(windows)]
#[path = "windows.rs"]
mod system;
#[cfg(windows)]
pub use system::with_icon;
#[cfg(not(any(windows, target_os = "linux")))]
#[path = "other.rs"]
mod system;

/// The picture of the program, as PNG, and whether it was made by `fire build`.
pub struct Program {
    pub icon: Option<Vec<u8>>,
    pub is_app: bool,
}

pub static PROGRAM: OnceLock<Program> = OnceLock::new();

fn icon() -> Option<&'static [u8]> {
    PROGRAM.get()?.icon.as_deref()
}

/// Whether the person is still writing the program, and wants to look inside the page.
fn is_draft() -> bool {
    PROGRAM.get().is_none_or(|p| !p.is_app)
}

/// What a click on something in a menu does.
#[derive(Clone, Debug, PartialEq)]
enum Act {
    /// Gives the app this message, as a button would.
    Send(String),
    Line,
    Quit,
    Fullscreen,
    Reload,
}

#[derive(Clone, Debug)]
struct Item {
    words: String,
    /// Like `Ctrl+Shift+S`, or empty.
    keys: String,
    act: Act,
}

/// How the window should look.
#[derive(Clone, Debug)]
struct Look {
    title: String,
    size: (i32, i32),
    least: (i32, i32),
    is_fixed: bool,
    is_dark: bool,
    menus: Vec<(String, Vec<Item>)>,
    /// With one, closing the window leaves the app running.
    tray: Option<Vec<Item>>,
    /// The message for the app in place of closing.
    on_close: Option<String>,
}

fn items(list: &Json) -> Option<Vec<Item>> {
    let Json::List(list) = list else { return None };
    let item = |i: &Json| {
        let text = |name: &str| Some(i.get(name)?.str()?.to_string());
        let act = match text("what")?.as_str() {
            "send" => Act::Send(text("message")?),
            "line" => Act::Line,
            "quit" => Act::Quit,
            "fullscreen" => Act::Fullscreen,
            "reload" => Act::Reload,
            _ => return None,
        };
        Some(Item { words: text("words")?, keys: text("keys")?, act })
    };
    list.iter().map(item).collect()
}

fn look(text: &str) -> Option<Look> {
    let all = json::parse(text).ok()?;
    let number = |name: &str| if let Some(Json::Int(n)) = all.get(name) { Some((*n).clamp(0, 20_000) as i32) } else { None };
    let flag = |name: &str| matches!(all.get(name), Some(Json::Bool(true)));
    let Json::List(menus) = all.get("menus")? else { return None };
    let menu = |m: &Json| Some((m.get("name")?.str()?.to_string(), items(m.get("commands")?)?));
    Some(Look {
        title: all.get("title")?.str()?.to_string(),
        size: (number("width")?.max(100), number("height")?.max(80)),
        least: (number("least_width")?, number("least_height")?),
        is_fixed: flag("fixed"),
        is_dark: flag("dark"),
        menus: menus.iter().map(menu).collect::<Option<_>>()?,
        tray: if flag("has_tray") { Some(items(all.get("tray")?)?) } else { None },
        on_close: Some(all.get("on_close")?.str()?.to_string()).filter(|m| !m.is_empty()),
    })
}

/// A key with the ones that are held: Ctrl, Shift and Alt.
#[derive(Clone, Debug, PartialEq)]
struct Keys {
    ctrl: bool,
    shift: bool,
    alt: bool,
    /// A capital letter, a digit, a sign, or a name such as `F5`.
    key: String,
}

const KEY_NAMES: [&str; 13] =
    ["Delete", "Insert", "Home", "End", "PageUp", "PageDown", "Left", "Right", "Up", "Down", "Enter", "Escape", "Space"];

fn keys(text: &str) -> Result<Option<Keys>, String> {
    if text.is_empty() {
        return Ok(None);
    }
    let wrong = || format!("{text:?} isn't a shortcut; write it like \"Ctrl+S\", \"Ctrl+Shift+Z\", \"Alt+Left\" or \"F5\"");
    let mut out = Keys { ctrl: false, shift: false, alt: false, key: String::new() };
    // The last one can be a plus itself.
    let (held, key) = match text.strip_suffix("++") {
        Some(held) => (held, "+"),
        None => text.rsplit_once('+').unwrap_or(("", text)),
    };
    for h in held.split('+').filter(|h| !h.is_empty()) {
        match h.to_ascii_lowercase().as_str() {
            "ctrl" | "cmd" | "cmdorctrl" => out.ctrl = true,
            "shift" => out.shift = true,
            "alt" => out.alt = true,
            _ => return Err(wrong()),
        }
    }
    let is_f = key.strip_prefix(['F', 'f']).and_then(|n| n.parse::<u8>().ok()).is_some_and(|n| (1..=12).contains(&n));
    let name = KEY_NAMES.iter().find(|n| n.eq_ignore_ascii_case(key));
    out.key = match name {
        Some(n) => n.to_string(),
        None if is_f => key.to_uppercase(),
        None if key.len() == 1 && (key.as_bytes()[0].is_ascii_alphanumeric() || "+-,.".contains(key)) => key.to_uppercase(),
        None => return Err(wrong()),
    };
    // A bare letter would get in the way of typing.
    if out.key.len() == 1 && !out.ctrl && !out.alt {
        return Err(format!("the shortcut {text:?} needs Ctrl or Alt, because people also type this key"));
    }
    Ok(Some(out))
}

/// What the page runs to give the app a message. `json` quotes it, so it can't end early.
fn script(message: &str) -> String {
    format!("window.fire && window.fire.send(JSON.parse({}))", json::quote(message).replace('\u{2028}', "\\u2028").replace('\u{2029}', "\\u2029"))
}

/// Whether an address belongs to the app. Others open in the browser.
fn is_own(address: &str, home: &str) -> bool {
    address.starts_with(home) || ["about:", "blob:", "data:"].iter().any(|s| address.starts_with(s))
}

// ---- the size from last time ----

fn folder() -> Option<PathBuf> {
    let base = match std::env::var_os(if cfg!(windows) { "LOCALAPPDATA" } else { "XDG_CONFIG_HOME" }) {
        Some(f) if !f.is_empty() => PathBuf::from(f),
        _ => PathBuf::from(std::env::var_os("HOME")?).join(".config"),
    };
    Some(base.join("Fire").join("apps"))
}

/// A name for files, made from the title.
fn plain_name(title: &str) -> String {
    let name: String = title.chars().map(|c| if c.is_alphanumeric() { c.to_ascii_lowercase() } else { '-' }).take(60).collect();
    let name = name.trim_matches('-');
    if name.is_empty() { "app".to_string() } else { name.to_string() }
}

/// Width, height and whether it filled the screen.
fn remembered(look: &Look) -> Option<(i32, i32, bool)> {
    if look.is_fixed {
        return None;
    }
    let text = std::fs::read_to_string(folder()?.join(plain_name(&look.title) + ".window")).ok()?;
    let parts: Vec<i32> = text.split_whitespace().filter_map(|p| p.parse().ok()).collect();
    let [width, height, full] = parts[..] else { return None };
    let fits = (100..20_000).contains(&width) && (80..20_000).contains(&height);
    fits.then_some((width.max(look.least.0), height.max(look.least.1), full != 0))
}

fn remember(look: &Look, width: i32, height: i32, is_full: bool) {
    if let Some(folder) = folder().filter(|_| !look.is_fixed) {
        let _ = std::fs::create_dir_all(&folder);
        let _ = std::fs::write(folder.join(plain_name(&look.title) + ".window"), format!("{width} {height} {}", is_full as i32));
    }
}

// ---- what the program can do ----

/// A window that the program waits for.
pub struct Window {
    is_closed: Arc<AtomicBool>,
    failed: Arc<Mutex<Option<String>>>,
}

impl Window {
    pub fn is_closed(&self) -> bool {
        self.is_closed.load(Ordering::Acquire)
    }

    /// Why the page couldn't be shown.
    pub fn take_error(&self) -> Option<String> {
        self.failed.lock().ok()?.take()
    }
}

/// What the thread with the window tells the program.
#[derive(Clone)]
struct Report {
    is_closed: Arc<AtomicBool>,
    #[cfg(windows)]
    failed: Arc<Mutex<Option<String>>>,
}

impl Report {
    fn closed(&self) {
        self.is_closed.store(true, Ordering::Release);
    }

    #[cfg(windows)]
    fn failed(&self, why: String) {
        if let Ok(mut f) = self.failed.lock() {
            *f = Some(why);
        }
        self.closed();
    }
}

static STARTED: OnceLock<Result<(), String>> = OnceLock::new();

/// Ends the program if it had a window. WebKit cleans up when a program ends, and would do that while
/// its own thread still works with the same things.
pub fn leave(is_good: bool) {
    #[cfg(target_os = "linux")]
    if matches!(STARTED.get(), Some(Ok(()))) {
        use std::io::Write;
        let _ = std::io::stdout().flush();
        unsafe { libc::_exit(!is_good as i32) };
    }
    let _ = is_good;
}

/// Starts the thread, and runs `work` on it.
fn on_its_thread<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> Result<T, String> {
    STARTED.get_or_init(system::start).clone()?;
    let (out, back) = std::sync::mpsc::channel();
    system::post(Box::new(move || {
        let _ = out.send(work());
    }));
    back.recv().map_err(|_| "the window stopped working".to_string())
}

/// Shows the page at `home`, which ends with a `/`. `key` lets it in.
pub fn open(text: &str, home: String, key: &str) -> Result<Window, String> {
    let look = look(text).ok_or("this isn't a description of a window; make one with `window` from `import \"desktop\"`")?;
    for item in look.menus.iter().flat_map(|m| &m.1).chain(look.tray.iter().flatten()) {
        keys(&item.keys)?;
    }
    let window = Window { is_closed: Arc::default(), failed: Arc::default() };
    let report = Report { is_closed: window.is_closed.clone(), #[cfg(windows)] failed: window.failed.clone() };
    let first = format!("{home}?{key}");
    on_its_thread(move || system::open(look, home, first, report))??;
    Ok(window)
}

#[derive(Clone, Copy, PartialEq)]
pub enum Pick {
    File,
    Files,
    Folder,
    Save,
}

/// Paths that the person chose. None if they changed their mind. `name` is the first idea for a new file.
pub fn pick(how: Pick, title: &str, kinds: Vec<String>, name: &str) -> Result<Vec<String>, String> {
    let (title, name) = (title.to_string(), name.to_string());
    // Both `png` and `.png` are fine, and nothing else can get into the pattern.
    let kinds = kinds.iter().map(|k| k.trim_start_matches(['*', '.']).chars().filter(|c| c.is_alphanumeric()).collect::<String>());
    let kinds: Vec<String> = kinds.filter(|k| !k.is_empty()).collect();
    on_its_thread(move || system::pick(how, &title, &kinds, &name))
}

/// Shows a message. With `is_question` there are two buttons, and the answer says which.
pub fn say(title: &str, text: &str, is_question: bool) -> Result<bool, String> {
    let (title, text) = (title.to_string(), text.to_string());
    on_its_thread(move || system::say(&title, &text, is_question))
}

pub fn notify(title: &str, text: &str) -> Result<(), String> {
    let (title, text) = (title.to_string(), text.to_string());
    on_its_thread(move || system::notify(&title, &text))
}

pub fn copy(text: &str) -> Result<(), String> {
    let text = text.replace('\0', "");
    on_its_thread(move || system::copy(&text))
}

pub fn paste() -> Result<Option<String>, String> {
    on_its_thread(system::paste)
}

#[derive(Clone, Copy)]
pub enum Change {
    Minimize,
    /// Or back to the size before.
    Maximize,
    Fullscreen,
    Close,
}

pub fn change(how: Change) -> Result<(), String> {
    on_its_thread(move || system::change(how))
}

/// Opens a website or mail address, or a file or folder, with the program that is usual for it.
/// Nothing else is allowed, because some addresses start programs with what is in them.
pub fn open_outside(address: &str) -> bool {
    let lower = address.to_ascii_lowercase();
    let is_address = ["http://", "https://", "mailto:"].iter().any(|s| lower.starts_with(s)) && !address.chars().any(char::is_control);
    if is_address {
        return crate::window::open_outside(address.as_ref());
    }
    std::path::absolute(address).is_ok_and(|p| p.exists() && crate::window::open_outside(p.as_os_str()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shortcuts() {
        let good = |text: &str, ctrl, shift, alt, key: &str| {
            assert_eq!(keys(text).unwrap().unwrap(), Keys { ctrl, shift, alt, key: key.to_string() }, "{text}");
        };
        good("Ctrl+S", true, false, false, "S");
        good("ctrl+shift+z", true, true, false, "Z");
        good("Alt+left", false, false, true, "Left");
        good("F11", false, false, false, "F11");
        good("Ctrl++", true, false, false, "+");
        good("Ctrl+,", true, false, false, ",");
        assert_eq!(keys(""), Ok(None));
        for bad in ["S", "Shift+S", "Ctrl+", "Ctrl+Foo", "F13", "Super+S", "Ctrl+é"] {
            assert!(keys(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn messages_stay_inside_their_text() {
        let s = script(r#"{"Open":"a\"); alert(1); (\""}"#);
        assert_eq!(s, r#"window.fire && window.fire.send(JSON.parse("{\"Open\":\"a\\\"); alert(1); (\\\"\"}"))"#);
        assert!(is_own("http://127.0.0.1:5/a", "http://127.0.0.1:5/") && !is_own("http://127.0.0.1:50/", "http://127.0.0.1:5/"));
        assert_eq!(plain_name("My ../ Notes!"), "my-----notes");
    }
}
