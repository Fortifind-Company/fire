//! Systems that Fire can't open real windows on yet.

use super::{Change, Look, Pick, Report};

pub fn start() -> Result<(), String> {
    Err("`Desktop` works on Windows and Linux so far; `Window.show` opens a browser window here".to_string())
}

pub fn post(_: Box<dyn FnOnce() + Send>) {}

pub fn open(_: Look, _: String, _: String, _: Report) -> Result<(), String> {
    start()
}

pub fn pick(_: Pick, _: &str, _: &[String], _: &str) -> Vec<String> {
    vec![]
}

pub fn say(_: &str, _: &str, _: bool) -> bool {
    false
}

pub fn notify(_: &str, _: &str) {}

pub fn copy(_: &str) {}

pub fn paste() -> Option<String> {
    None
}

pub fn change(_: Change) {}
