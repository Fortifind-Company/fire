//! Where the files of a program come from: the disk, or an app made by `kpp build`.
//!
//! An app is a copy of `kpp` with the program's files after it. The end of the file says how long
//! that part is, followed by `MARK`.

use std::cell::RefCell;
use std::collections::HashMap;
use std::io::{Error, ErrorKind, Read, Result, Seek, SeekFrom};
use std::path::{Path, PathBuf};

const MARK: &[u8; 8] = b"K++\0\0APP";
/// What it was when K++ was called Fire. Such apps may be replaced too.
const OLD_MARK: &[u8; 8] = b"FIRE\0APP";

/// The name for the picture of an app. No file of a program can have it.
const ICON: &str = "\0icon";

#[derive(Default)]
pub struct Files {
    /// Names are relative to this folder.
    root: PathBuf,
    /// Name, a number for the file (it can have more than one name) and text.
    app: Option<HashMap<String, (u64, String)>>,
    /// Whether `app` came from `Files::given`.
    given: bool,
    /// What was read so far, for `kpp build`.
    read: RefCell<Vec<(String, PathBuf, String)>>,
}

impl Files {
    pub fn in_folder(root: &Path) -> Files {
        Files { root: root.to_path_buf(), ..Default::default() }
    }

    /// Files that only exist here, by name.
    pub fn given(files: HashMap<String, String>) -> Files {
        let files = files.into_iter().enumerate().map(|(i, (name, text))| (tidy(&name), (i as u64, text)));
        Files { app: Some(files.collect()), given: true, ..Default::default() }
    }

    pub fn is_app(&self) -> bool {
        self.app.is_some()
    }

    /// The picture of a program: `notes.png` next to `notes.kpp`.
    pub fn icon(&self, main: &str) -> Option<Vec<u8>> {
        match &self.app {
            Some(app) => crate::bytes::from_base64(&app.get(ICON)?.1),
            None => std::fs::read(self.root.join(main).with_extension("png")).ok().filter(|b| b.starts_with(b"\x89PNG")),
        }
    }

    /// The text of a file, and a path that is the same for every name of this file.
    pub fn read(&self, name: &Path) -> Result<(PathBuf, String)> {
        let key = name.to_string_lossy().into_owned();
        if let Some(app) = &self.app {
            let key = if self.given { tidy(&key) } else { key };
            let missing = if self.given { "it isn't one of the given files" } else { "not in this app" };
            let (id, text) = app.get(&key).ok_or(Error::new(ErrorKind::NotFound, missing))?;
            return Ok((PathBuf::from(id.to_string()), text.clone()));
        }
        let path = self.root.join(name);
        let text = std::fs::read_to_string(&path)?;
        let id = path.canonicalize().unwrap_or(path);
        self.read.borrow_mut().push((key, id.clone(), text.clone()));
        Ok((id, text))
    }

    /// Where libraries for a file of the program are, if that is on this computer.
    pub fn folder_of(&self, name: &str) -> Option<PathBuf> {
        if self.given {
            return None;
        }
        let folder = Path::new(name).parent().unwrap_or(Path::new(""));
        match &self.app {
            // They lie next to the app as they did next to the program.
            Some(_) => Some(std::env::current_exe().ok()?.parent()?.join(folder)),
            None => Some(self.root.join(folder)),
        }
    }

    /// Writes `kpp` and the files that were read as one program. The first file is the main one.
    /// A `windowed` app starts without a console on Windows.
    pub fn write_app(&self, to: &Path, windowed: bool, icon: Option<Vec<u8>>) -> std::result::Result<(), String> {
        if to.exists() && !matches!(open(to), Ok(Some(_))) {
            return Err(format!("{} exists and wasn't made by `kpp build`, so it stays as it is", to.display()));
        }
        let fail = |e: Error| format!("can't write {}: {e}", to.display());
        let mut out = std::fs::read(std::env::current_exe().map_err(fail)?).map_err(fail)?;
        if windowed && cfg!(windows) {
            hide_console(&mut out);
        }
        #[cfg(windows)]
        if let Some(png) = &icon {
            out = crate::desktop::with_icon(&out, to, png)?;
        }
        let start = out.len();
        let mut read = self.read.borrow().clone();
        if let Some(png) = icon {
            read.push((ICON.to_string(), PathBuf::from(ICON), crate::bytes::to_base64(&png)));
        }
        for (name, id, text) in read.iter() {
            let number = read.iter().position(|(_, i, _)| i == id).expect("it is in the list") as u64;
            out.extend(number.to_le_bytes());
            for part in [name, text] {
                out.extend((part.len() as u64).to_le_bytes());
                out.extend(part.as_bytes());
            }
        }
        out.extend(((out.len() - start) as u64).to_le_bytes());
        out.extend(MARK);
        std::fs::write(to, out).map_err(fail)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(to, std::fs::Permissions::from_mode(0o755)).map_err(fail)?;
        }
        Ok(())
    }
}

/// Marks a Windows program as one with windows instead of a console.
fn hide_console(exe: &mut [u8]) {
    let head = exe.get(0x3C..0x40).map(|b| u32::from_le_bytes(b.try_into().expect("4 bytes")) as usize);
    // The field `Subsystem`: 3 is a console program, 2 has windows.
    if let Some([kind, _]) = head.and_then(|h| exe.get_mut(h + 24 + 68..h + 24 + 70)) {
        *kind = 2;
    }
}

/// The same name for `a/../b.kpp`, `.\b.kpp` and `b.kpp`.
fn tidy(name: &str) -> String {
    let mut out: Vec<&str> = Vec::new();
    for part in name.split(['/', '\\']) {
        match part {
            "" | "." => {}
            ".." if out.last().is_some_and(|p| *p != "..") => {
                out.pop();
            }
            _ => out.push(part),
        }
    }
    out.join("/")
}

/// The name of the main file and all files, if this is an app.
fn open(path: &Path) -> Result<Option<(String, Files)>> {
    let mut f = std::fs::File::open(path)?;
    let size = f.metadata()?.len();
    let mut end = [0; 16];
    if size < 16 {
        return Ok(None);
    }
    f.seek(SeekFrom::Start(size - 16))?;
    f.read_exact(&mut end)?;
    let len = u64::from_le_bytes(end[..8].try_into().expect("8 bytes"));
    if ![MARK, OLD_MARK].iter().any(|m| end[8..] == m[..]) || len > size - 16 {
        return Ok(None);
    }
    f.seek(SeekFrom::Start(size - 16 - len))?;
    let mut data = vec![0; len as usize];
    f.read_exact(&mut data)?;
    Ok(parse(&data))
}

fn parse(mut data: &[u8]) -> Option<(String, Files)> {
    let mut main = None;
    let mut app = HashMap::new();
    while !data.is_empty() {
        let mut take = |n: usize| {
            let part = data.get(..n)?;
            data = &data[n..];
            Some(part)
        };
        let mut number = || Some(u64::from_le_bytes(take(8)?.try_into().ok()?));
        let id = number()?;
        let len = number()?;
        let name = String::from_utf8(take(len as usize)?.to_vec()).ok()?;
        let len = u64::from_le_bytes(take(8)?.try_into().ok()?);
        let text = String::from_utf8(take(len as usize)?.to_vec()).ok()?;
        main.get_or_insert(name.clone());
        app.insert(name, (id, text));
    }
    Some((main?, Files { app: Some(app), ..Default::default() }))
}

/// The program inside this `kpp`, if it is an app.
pub fn own_app() -> Option<(String, Files)> {
    open(&std::env::current_exe().ok()?).ok()?
}

/// Lets a Windows console show colors, instead of the letters that ask for them.
pub fn show_colors() {
    #[cfg(windows)]
    {
        #[link(name = "kernel32")]
        extern "system" {
            fn GetStdHandle(which: u32) -> isize;
            fn GetConsoleMode(console: isize, mode: *mut u32) -> i32;
            fn SetConsoleMode(console: isize, mode: u32) -> i32;
        }
        const OUTPUT: u32 = -11i32 as u32;
        const COLORS: u32 = 4;
        let mut mode = 0;
        unsafe {
            let console = GetStdHandle(OUTPUT);
            // It fails when the output goes to a file or another program, where nothing is to do.
            if GetConsoleMode(console, &mut mode) != 0 && mode & COLORS == 0 {
                SetConsoleMode(console, mode | COLORS);
            }
        }
    }
}

/// Whether the console closes when this program ends, as after a double click.
pub fn owns_console() -> bool {
    #[cfg(windows)]
    {
        #[link(name = "kernel32")]
        extern "system" {
            fn GetConsoleProcessList(list: *mut u32, len: u32) -> u32;
        }
        let mut list = [0; 2];
        return unsafe { GetConsoleProcessList(list.as_mut_ptr(), 2) } == 1;
    }
    #[cfg(not(windows))]
    false
}
