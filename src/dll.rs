//! Finds libraries of other languages, loads them and looks up their functions.
//!
//! A name without a folder means one of the system's own libraries or a file next to the program.
//! Nothing else is searched, so a file in some other folder can't take the place of the right one.

use crate::diag::Diag;
use crate::ir::Library;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

pub struct Problem {
    pub msg: String,
    pub help: String,
}

fn problem<T>(msg: impl Into<String>, help: impl Into<String>) -> Result<T, Problem> {
    Err(Problem { msg: msg.into(), help: help.into() })
}

/// The file name of a library on this system.
fn file_name(name: &str) -> String {
    // Programs from Windows may have `\\` in their paths.
    let name = if cfg!(windows) { name.to_string() } else { name.replace('\\', "/") };
    let name = name.as_str();
    let (folder, last) = match name.rfind(['/', '\\']) {
        Some(i) => name.split_at(i + 1),
        None => ("", name),
    };
    let last = match last {
        "c" | "m" if folder.is_empty() => {
            return match std::env::consts::OS {
                "windows" => "ucrtbase.dll".to_string(),
                "macos" => "libSystem.dylib".to_string(),
                _ => format!("lib{last}.so.6"),
            }
        }
        l => l,
    };
    let known = [".dll", ".so", ".dylib", ".exe", ".pyd", ".node", ".drv", ".cpl", ".ocx"];
    if known.iter().any(|e| last.to_lowercase().ends_with(e)) || last.contains(".so.") {
        return format!("{folder}{last}");
    }
    let (start, end) = (std::env::consts::DLL_PREFIX, std::env::consts::DLL_SUFFIX);
    format!("{folder}{start}{last}{end}")
}

/// Where a library is. `folder` is the one of the program, if it is on this computer.
fn find(name: &str, folder: Option<&Path>) -> Result<PathBuf, Problem> {
    if name == PYTHON {
        let help = match cfg!(windows) {
            true => "install it from python.org (the usual one for 64 bits), or write where it is: \"C:/Python314/python314.dll\"",
            false => "install its library: `sudo apt install libpython3-dev` on Debian and Ubuntu, `sudo dnf install python3-libs` on Fedora. Or write where it is: \"/usr/lib/libpython3.14.so.1.0\"",
        };
        return python().map_or_else(|| problem("can't find Python on this computer", help), Ok);
    }
    let file = file_name(name);
    let has_folder = file.contains(['/', '\\']);
    if name.trim().is_empty() {
        return problem("this library has no name", "write its file name, for example \"c\" or \"./mylib\"");
    }
    if !has_folder {
        if let Some(path) = in_system(&file) {
            return Ok(path);
        }
    }
    if !cfg!(windows) && WINDOWS_ONLY.contains(&name.to_lowercase().trim_end_matches(".dll")) {
        return problem(
            format!("`{name}` is a library of Windows, and this computer has another system"),
            "look for a library that does the same here; many functions of the system are in \"c\"",
        );
    }
    let Some(folder) = folder else {
        return problem(
            format!("`{name}` isn't one of the system's libraries"),
            "a program that isn't in a folder on this computer can only use those",
        );
    };
    let folder = if folder.as_os_str().is_empty() { Path::new(".") } else { folder };
    let path = folder.join(&file);
    if path.is_file() {
        // The system wants to know the whole path, and with `\` only.
        let path = std::path::absolute(&path).unwrap_or(path);
        return Ok(path);
    }
    // Not every compiler puts `lib` in front.
    let short = folder.join(file.replace(&format!("{}{}", std::env::consts::DLL_PREFIX, last_part(name)), last_part(name)));
    if !cfg!(windows) && short.is_file() {
        return Ok(std::path::absolute(&short).unwrap_or(short));
    }
    let place = std::path::absolute(folder).unwrap_or(folder.to_path_buf());
    match has_folder {
        true => problem(format!("there is no file {}", place.join(&file).display()), "the path starts at the folder of the file that this is written in"),
        false => problem(
            format!("can't find the library `{name}`"),
            format!("put {file} into the folder {}, or write its path: \"{}/{file}\"", place.display(), if cfg!(windows) { "C:/tools" } else { "/opt/tools" }),
        ),
    }
}

/// What programs for Windows use most. No other system has them.
const WINDOWS_ONLY: [&str; 16] = [
    "advapi32", "bcrypt", "comctl32", "comdlg32", "crypt32", "dwmapi", "gdi32", "kernel32", "ntdll", "ole32", "psapi", "shell32",
    "ucrtbase", "user32", "winmm", "ws2_32",
];

/// The name without its folder.
fn last_part(name: &str) -> &str {
    name.rsplit(['/', '\\']).next().unwrap_or(name)
}

/// This name means the library of the Python that is installed, which has its version in the name.
const PYTHON: &str = "python";

/// The environment that is active, the first Python in `PATH`, or the newest that was installed.
#[cfg(windows)]
fn python() -> Option<PathBuf> {
    let active = std::env::var_os("VIRTUAL_ENV").and_then(|folder| {
        let about = std::fs::read_to_string(Path::new(&folder).join("pyvenv.cfg")).ok()?;
        about.lines().find_map(|l| Some(PathBuf::from(l.split_once('=').filter(|(k, _)| k.trim() == "home")?.1.trim())))
    });
    let path = std::env::var_os("PATH").unwrap_or_default();
    let in_path = std::env::split_paths(&path).filter(|p| p.is_absolute() && p.join("python.exe").is_file());
    active.into_iter().chain(in_path).chain(system::pythons()).find_map(|folder| python_in(&folder))
}

/// The newest `python3XX.dll` in a folder that this program can load.
#[cfg(windows)]
fn python_in(folder: &Path) -> Option<PathBuf> {
    let version = |name: &str| name.to_lowercase().strip_prefix("python3")?.strip_suffix(".dll")?.parse::<u32>().ok();
    let files = std::fs::read_dir(folder).ok()?.flatten();
    let found = files.filter_map(|f| Some((version(f.file_name().to_str()?)?, f.path())));
    let usable = |path: &Path| Image::read(path).is_some_and(|i| i.unusable(path).is_none());
    found.filter(|(_, path)| usable(path)).max().map(|(_, path)| path)
}

/// The environment that is active, the first Python in `PATH`, or the newest that was installed.
#[cfg(unix)]
fn python() -> Option<PathBuf> {
    let end = if cfg!(target_os = "macos") { ".dylib" } else { ".so.1.0" };
    let active = std::env::var_os("VIRTUAL_ENV").map(|folder| Path::new(&folder).join("bin"));
    let path = std::env::var_os("PATH").unwrap_or_default();
    let found = active.into_iter().chain(std::env::split_paths(&path)).filter(|p| p.is_absolute()).find_map(|folder| {
        // The real one has its version in the name, and its library is near it.
        let real = folder.join("python3").canonicalize().ok()?;
        let version = real.file_name()?.to_str()?.strip_prefix("python3.")?.parse::<u32>().ok()?;
        let file = format!("libpython3.{version}{end}");
        let root = real.parent()?.parent()?;
        let near = ["lib", "lib64"].map(|l| root.join(l).join(&file)).into_iter().find(|p| p.is_file());
        near.or_else(|| in_system(&file))
    });
    found.or_else(|| (8..40).rev().find_map(|v| in_system(&format!("libpython3.{v}{end}"))))
}

#[cfg(windows)]
mod system {
    use std::os::windows::ffi::{OsStrExt, OsStringExt};
    use std::path::{Path, PathBuf};

    #[link(name = "kernel32")]
    extern "system" {
        fn LoadLibraryExW(name: *const u16, file: usize, flags: u32) -> usize;
        fn GetProcAddress(library: usize, name: *const u8) -> *const u8;
        fn GetSystemDirectoryW(to: *mut u16, len: u32) -> u32;
        fn GetLastError() -> u32;
        fn SetLastError(code: u32);
        fn SetThreadErrorMode(mode: u32, old: *mut u32) -> i32;
    }

    #[link(name = "advapi32")]
    extern "system" {
        fn RegOpenKeyExW(key: isize, name: *const u16, options: u32, access: u32, to: *mut isize) -> i32;
        fn RegEnumKeyW(key: isize, i: u32, to: *mut u16, len: u32) -> i32;
        fn RegGetValueW(key: isize, name: *const u16, value: *const u16, kinds: u32, kind: *mut u32, to: *mut u16, size: *mut u32) -> i32;
        fn RegCloseKey(key: isize) -> i32;
    }

    /// The folders of all installed Pythons, the newest first.
    pub fn pythons() -> Vec<PathBuf> {
        const USER: isize = 0x8000_0001_u32 as i32 as isize;
        const MACHINE: isize = 0x8000_0002_u32 as i32 as isize;
        const READ: u32 = 0x2_0019;
        const TEXT: u32 = 2;
        let wide = |s: &str| -> Vec<u16> { s.encode_utf16().chain([0]).collect() };
        let until_zero = |s: &[u16]| String::from_utf16_lossy(s.split(|c| *c == 0).next().unwrap_or_default());
        let mut all: Vec<(u32, PathBuf)> = vec![];
        for root in [USER, MACHINE] {
            let mut key = 0;
            if unsafe { RegOpenKeyExW(root, wide("Software\\Python\\PythonCore").as_ptr(), 0, READ, &mut key) } != 0 {
                continue;
            }
            let mut name = [0; 256];
            for i in 0.. {
                if unsafe { RegEnumKeyW(key, i, name.as_mut_ptr(), name.len() as u32) } != 0 {
                    break;
                }
                let version = until_zero(&name);
                let digits = version.strip_prefix("3.").map(|v| v.split(|c: char| !c.is_ascii_digit()).next().unwrap_or_default());
                let Some(Ok(number)) = digits.map(str::parse) else { continue };
                let (mut to, place) = ([0; 1024], wide(&format!("{version}\\InstallPath")));
                let mut size = size_of_val(&to) as u32;
                let got = unsafe {
                    RegGetValueW(key, place.as_ptr(), std::ptr::null(), TEXT, std::ptr::null_mut(), to.as_mut_ptr(), &mut size)
                };
                if got == 0 {
                    all.push((number, PathBuf::from(until_zero(&to))));
                }
            }
            unsafe { RegCloseKey(key) };
        }
        all.sort_by_key(|(number, _)| std::cmp::Reverse(*number));
        all.into_iter().map(|(_, path)| path).collect()
    }

    pub fn last_error() -> u32 {
        unsafe { GetLastError() }
    }

    pub fn set_last_error(code: u32) {
        unsafe { SetLastError(code) }
    }

    pub fn folder() -> PathBuf {
        let mut name = [0; 300];
        let len = unsafe { GetSystemDirectoryW(name.as_mut_ptr(), name.len() as u32) };
        PathBuf::from(std::ffi::OsString::from_wide(&name[..(len as usize).min(name.len())]))
    }

    /// The number of the error if it doesn't work.
    pub fn load(path: &Path) -> Result<usize, u32> {
        const FROM_ITS_FOLDER: u32 = 0x100;
        const FROM_SYSTEM: u32 = 0x800;
        const NO_WINDOWS: u32 = 0x8001;
        let flags = if path.is_absolute() { FROM_ITS_FOLDER | FROM_SYSTEM } else { FROM_SYSTEM };
        let name: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
        let mut before = 0;
        unsafe {
            // Otherwise the system shows a message of its own for some broken files.
            SetThreadErrorMode(NO_WINDOWS, &mut before);
            let library = LoadLibraryExW(name.as_ptr(), 0, flags);
            let error = GetLastError();
            SetThreadErrorMode(before, std::ptr::null_mut());
            if library == 0 { Err(error) } else { Ok(library) }
        }
    }

    pub fn function(library: usize, name: &str) -> *const u8 {
        let name: Vec<u8> = name.bytes().chain([0]).collect();
        unsafe { GetProcAddress(library, name.as_ptr()) }
    }
}

#[cfg(unix)]
mod system {
    use std::ffi::{c_char, c_int, c_void, CStr, CString};
    use std::path::Path;

    extern "C" {
        fn dlopen(name: *const c_char, flags: c_int) -> *mut c_void;
        fn dlsym(library: *mut c_void, name: *const c_char) -> *const c_void;
        fn dlerror() -> *const c_char;
        #[cfg_attr(target_os = "macos", link_name = "__error")]
        fn __errno_location() -> *mut c_int;
    }

    pub fn last_error() -> u32 {
        unsafe { *__errno_location() as u32 }
    }

    pub fn set_last_error(code: u32) {
        unsafe { *__errno_location() = code as c_int }
    }

    /// The file of a loaded library.
    #[cfg(target_os = "linux")]
    pub fn place(library: usize) -> Option<std::path::PathBuf> {
        use std::os::unix::ffi::OsStrExt;
        /// The start of `struct link_map`.
        #[repr(C)]
        struct Loaded {
            address: usize,
            name: *const c_char,
        }
        extern "C" {
            fn dlinfo(library: *mut c_void, what: c_int, to: *mut *const Loaded) -> c_int;
        }
        const LOADED: c_int = 2;
        let mut loaded = std::ptr::null();
        unsafe {
            if dlinfo(library as *mut c_void, LOADED, &mut loaded) != 0 {
                return None;
            }
            let name = std::ffi::OsStr::from_bytes(CStr::from_ptr((*loaded).name).to_bytes());
            (!name.is_empty()).then(|| name.into())
        }
    }

    #[cfg(not(target_os = "linux"))]
    pub fn place(_: usize) -> Option<std::path::PathBuf> {
        None
    }

    pub fn load(path: &Path) -> Result<usize, String> {
        use std::os::unix::ffi::OsStrExt;
        const NOW: c_int = 2;
        const FOR_ALL: c_int = if cfg!(target_os = "macos") { 8 } else { 0x100 };
        // The parts of numpy and others expect the functions of Python to be there.
        let is_python = path.file_name().is_some_and(|n| n.to_string_lossy().starts_with("libpython"));
        let flags = if is_python { NOW | FOR_ALL } else { NOW };
        let name = CString::new(path.as_os_str().as_bytes()).map_err(|_| "its name has a zero in it".to_string())?;
        unsafe {
            let library = dlopen(name.as_ptr(), flags);
            match library.is_null() {
                false => Ok(library as usize),
                true => {
                    let why = dlerror();
                    Err(if why.is_null() { "unknown reason".into() } else { CStr::from_ptr(why).to_string_lossy().into_owned() })
                }
            }
        }
    }

    pub fn function(library: usize, name: &str) -> *const u8 {
        CString::new(name).map_or(std::ptr::null(), |n| unsafe { dlsym(library as *mut c_void, n.as_ptr()) }.cast())
    }
}

pub use system::{last_error, set_last_error};
#[cfg(windows)]
pub use system::folder as system_folder;

/// A function that is needed so rarely that its library isn't loaded at every start.
#[cfg(windows)]
pub fn of_system(file: &str, name: &str) -> Option<*const u8> {
    let f = system::function(open(&in_system(file)?).ok()?, name);
    (!f.is_null()).then_some(f)
}

/// The path of a library that belongs to the system.
#[cfg(windows)]
fn in_system(file: &str) -> Option<PathBuf> {
    // These names have no files. The system knows what they stand for.
    let is_set = |f: &str| f.starts_with("api-ms-") || f.starts_with("ext-ms-");
    if is_set(&file.to_lowercase()) {
        return Some(PathBuf::from(file));
    }
    let path = system::folder().join(file);
    path.is_file().then_some(path)
}

#[cfg(unix)]
fn in_system(file: &str) -> Option<PathBuf> {
    if system::load(Path::new(file)).is_ok() {
        return Some(PathBuf::from(file));
    }
    // `libz.so` is only there for compilers. Programs use `libz.so.1`, with a version in its name.
    if !cfg!(target_os = "linux") || !file.ends_with(".so") {
        return None;
    }
    let near = format!("/usr/lib/{}-linux-gnu", std::env::consts::ARCH);
    let start = format!("{file}.");
    let mut found: Vec<(Vec<u32>, String)> = vec![];
    for folder in [&near, "/usr/lib64", "/lib64", "/usr/lib", "/lib", "/usr/local/lib"] {
        for f in std::fs::read_dir(folder).into_iter().flatten().flatten() {
            let Ok(name) = f.file_name().into_string() else { continue };
            let version = name.strip_prefix(&start).map(|v| v.split('.').map(str::parse).collect());
            if let Some(Ok(version)) = version {
                found.push((version, name));
            }
        }
    }
    // The newest first. `libz.so.1` is a better name than `libz.so.1.3`, which is the same file.
    found.sort_by(|(a, _), (b, _)| b[0].cmp(&a[0]).then(a.len().cmp(&b.len())).then(b.cmp(a)));
    found.into_iter().map(|(_, name)| PathBuf::from(name)).find(|p| system::load(p).is_ok())
}

/// Loaded libraries stay until the end of the program.
static LOADED: Mutex<Option<HashMap<PathBuf, usize>>> = Mutex::new(None);

fn open(path: &Path) -> Result<usize, Problem> {
    let mut loaded = LOADED.lock().expect("nothing fails while it is locked");
    let loaded = loaded.get_or_insert_default();
    if let Some(library) = loaded.get(path) {
        return Ok(*library);
    }
    let library = system::load(path).or_else(|code| cant_load(path, code))?;
    loaded.insert(path.to_path_buf(), library);
    Ok(library)
}

#[cfg(unix)]
fn cant_load<T>(path: &Path, why: String) -> Result<T, Problem> {
    let msg = format!("can't load {}", path.display());
    let image = Image::read(path);
    if let Some(d) = image.as_ref().and_then(|i| i.unusable(path)) {
        return Err(d);
    }
    let missing: Vec<String> = image.iter().flat_map(|i| i.imports()).filter(|f| in_system(f).is_none()).collect();
    match missing.as_slice() {
        [] => problem(msg, why),
        all => problem(
            format!("{msg}: it needs {}", all.join(", ")),
            "install that, or put it into the same folder and build this library with `-Wl,-rpath,'$ORIGIN'`, which makes Linux look there",
        ),
    }
}

#[cfg(windows)]
fn cant_load<T>(path: &Path, code: u32) -> Result<T, Problem> {
    let msg = format!("can't load {}", path.display());
    let image = Image::read(path);
    if let Some(d) = image.as_ref().and_then(|i| i.unusable(path)) {
        return Err(d);
    }
    match code {
        126 | 127 => {
            let folder = path.parent().unwrap_or(Path::new(""));
            let missing = |f: &String| in_system(f).is_none() && !folder.join(f).is_file();
            let missing: Vec<String> = image.iter().flat_map(|i| i.imports()).filter(missing).collect();
            match missing.as_slice() {
                [] => problem(msg, "it needs another library that isn't there, or a newer one"),
                all => problem(format!("{msg}: it needs {}", all.join(", ")), "put that into the same folder; it usually comes with the library or its compiler"),
            }
        }
        193 => problem(msg, "the file is damaged, or not a library for this kind of computer"),
        1114 => problem(msg, "the library itself failed when it started"),
        _ => problem(msg, std::io::Error::from_raw_os_error(code as i32).to_string()),
    }
}

/// A library that doesn't belong to the system, with its name from the folder of the program.
pub fn own_file(library: &Library) -> Result<Option<(PathBuf, String)>, Problem> {
    if library.name == PYTHON {
        return Ok(None);
    }
    let path = find(&library.name, library.folder.get().and_then(|f| f.as_deref()))?;
    let name = file_name(&library.name);
    let is_system = !name.contains(['/', '\\']) && in_system(&name).is_some();
    // One with a whole path stays where it is.
    Ok((!is_system && !Path::new(&name).is_absolute()).then_some((path, name)))
}

/// The machine code of a function.
pub fn function(library: &Library, name: &str) -> Result<*const u8, (bool, Problem)> {
    let folder = library.folder.get().and_then(|f| f.as_deref());
    let path = find(&library.name, folder).map_err(|p| (true, p))?;
    let handle = open(&path).map_err(|p| (true, p))?;
    let f = look_up(library, handle, name);
    if f.is_null() {
        return Err((false, no_function(&library.name, name, known(&path, handle))));
    }
    Ok(f)
}

fn look_up(library: &Library, handle: usize, name: &str) -> *const u8 {
    let f = system::function(handle, name);
    // Windows has `sin` and the like in the library of C, and Linux next to it.
    if f.is_null() && cfg!(target_os = "linux") && library.name == "c" {
        if let Ok(maths) = open(Path::new("libm.so.6")) {
            return system::function(maths, name);
        }
    }
    f
}

/// The names of the functions in a library that was loaded.
#[cfg(windows)]
fn known(path: &Path, _: usize) -> Option<Vec<String>> {
    Image::read(path).map(|i| i.exports())
}

#[cfg(unix)]
fn known(path: &Path, handle: usize) -> Option<Vec<String>> {
    Image::read(&system::place(handle).unwrap_or(path.to_path_buf())).map(|i| i.exports())
}

/// The mistakes in what a program says about its libraries, without loading them.
pub fn check(library: &Library) -> Vec<Diag> {
    let diag = |span, p: Problem| Diag::new(span, p.msg).help(p.help);
    let folder = library.folder.get().and_then(|f| f.as_deref());
    let path = match find(&library.name, folder) {
        Ok(p) => p,
        Err(p) => return vec![diag(library.span, p)],
    };
    // A library of the system is loaded already, and knows best what it has.
    #[cfg(unix)]
    if !path.is_absolute() {
        let Ok(handle) = open(&path) else { return vec![] };
        let missing = library.functions.iter().filter(|f| look_up(library, handle, &f.name).is_null());
        return missing.map(|f| diag(f.span, no_function(&library.name, &f.name, known(&path, handle)))).collect();
    }
    let Some(image) = Image::read(&path) else { return vec![] };
    if let Some(p) = image.unusable(&path) {
        return vec![diag(library.span, p)];
    }
    let known = image.exports();
    // On Linux, the functions of the libraries that it needs can be found through it.
    #[cfg(unix)]
    let others: Vec<usize> = image.imports().iter().filter_map(|i| open(&in_system(i)?).ok()).collect();
    #[cfg(windows)]
    let others: Vec<usize> = vec![];
    let is_there = |f: &str| known.binary_search_by(|k| k.as_str().cmp(f)).is_ok() || others.iter().any(|o| !system::function(*o, f).is_null());
    let missing = library.functions.iter().filter(|f| !is_there(&f.name));
    missing.map(|f| diag(f.span, no_function(&library.name, &f.name, Some(known.clone())))).collect()
}

fn no_function(library: &str, name: &str, known: Option<Vec<String>>) -> Problem {
    let msg = format!("`{library}` has no function `{name}`");
    let known = known.unwrap_or_default();
    let cpp = format!("?{name}@@");
    let mangled = |k: &&String| k.starts_with(&cpp) || k.strip_prefix("_Z").is_some_and(|k| k.trim_start_matches(|c: char| c.is_ascii_digit()).starts_with(name));
    let help = if known.iter().any(|k| mangled(&k)) {
        format!("it is there, but as C++ names it. In the C++ code, write `extern \"C\"` in front of `{name}`")
    } else if let Some(wide) = known.iter().find(|k| cfg!(windows) && **k == format!("{name}W")) {
        format!("Windows has it as `{wide}`: write `= \"{wide}\"` at the end of this line, and use `wstr` for its texts")
    } else if known.is_empty() && !cfg!(windows) {
        "it offers no functions by name. In C they must not be `static`, in C++ they need `extern \"C\"`, in Rust `#[unsafe(no_mangle)] pub extern \"C\"`".to_string()
    } else if known.is_empty() {
        "it offers no functions by name. In C and C++ write `__declspec(dllexport)` in front of them, in Rust `#[unsafe(no_mangle)] pub extern \"C\"`".to_string()
    } else if let Some(near) = crate::check::closest(name, known.iter().map(|s| s.as_str())) {
        near
    } else if known.len() <= 12 {
        format!("it has: {}", known.join(", "))
    } else {
        "look for the right name in its documentation; capital letters matter".to_string()
    };
    Problem { msg, help }
}

#[cfg(windows)]
use pe::Image;
#[cfg(unix)]
use crate::elf::Image;

#[cfg(windows)]
mod pe {
use super::Problem;
use std::path::Path;

/// The parts of a library file of Windows that say what is in it.
pub struct Image {
    data: Vec<u8>,
    machine: u16,
    /// Where the tables with exports, imports and so on are.
    tables: usize,
    /// Address, size and place in the file.
    sections: Vec<(u32, u32, u32)>,
}

impl Image {
    pub fn read(path: &Path) -> Option<Image> {
        let data = std::fs::read(path).ok()?;
        let mut image = Image { data, machine: 0, tables: 0, sections: vec![] };
        if image.data.get(..2)? != b"MZ" {
            return None;
        }
        let head = image.u32(0x3C)? as usize;
        if image.data.get(head..head + 4)? != b"PE\0\0" {
            return None;
        }
        image.machine = image.u16(head + 4)?;
        let (count, optional) = (image.u16(head + 6)? as usize, image.u16(head + 20)? as usize);
        // Files for 32 bits have a shorter head.
        image.tables = head + 24 + if image.u16(head + 24)? == 0x20B { 112 } else { 96 };
        for i in 0..count {
            let at = head + 24 + optional + i * 40;
            let size = image.u32(at + 8)?.max(image.u32(at + 16)?);
            image.sections.push((image.u32(at + 12)?, size, image.u32(at + 20)?));
        }
        Some(image)
    }

    fn u16(&self, at: usize) -> Option<u16> {
        Some(u16::from_le_bytes(self.data.get(at..at + 2)?.try_into().ok()?))
    }

    fn u32(&self, at: usize) -> Option<u32> {
        Some(u32::from_le_bytes(self.data.get(at..at + 4)?.try_into().ok()?))
    }

    /// Where something is in the file.
    fn place(&self, address: u32) -> Option<usize> {
        let (start, _, file) = self.sections.iter().find(|(s, size, _)| address >= *s && address - s < *size)?;
        Some((address - start + file) as usize)
    }

    fn text(&self, address: u32) -> Option<String> {
        let rest = self.data.get(self.place(address)?..)?;
        let end = rest.iter().position(|b| *b == 0)?;
        Some(String::from_utf8_lossy(&rest[..end]).into_owned())
    }

    /// Where a table starts.
    fn table(&self, i: usize) -> Option<usize> {
        let address = self.u32(self.tables + i * 8)?;
        if address == 0 { None } else { self.place(address) }
    }

    /// The names of all functions, in order.
    pub fn exports(&self) -> Vec<String> {
        let names = || {
            let table = self.table(0)?;
            let (count, names) = (self.u32(table + 24)?, self.place(self.u32(table + 32)?)?);
            Some((0..count as usize).map_while(|i| self.text(self.u32(names + i * 4)?)).collect::<Vec<_>>())
        };
        let mut names = names().unwrap_or_default();
        names.sort_unstable();
        names
    }

    /// The names of the libraries that this one needs.
    pub fn imports(&self) -> Vec<String> {
        let Some(table) = self.table(1) else { return vec![] };
        let name = |i: usize| self.u32(table + i * 20 + 12).filter(|a| *a != 0).and_then(|a| self.text(a));
        (0..).map_while(name).collect()
    }

    /// Why no program of this kind can load the file.
    pub fn unusable(&self, path: &Path) -> Option<Problem> {
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        let bits = |m| match m {
            0x14C => "32-bit programs",
            0xAA64 => "computers with an ARM processor",
            0x8664 => "64-bit programs",
            _ => "another kind of computer",
        };
        let own = if cfg!(target_arch = "aarch64") { 0xAA64 } else { 0x8664 };
        const DOTNET: usize = 14;
        if self.table(DOTNET).is_some() && self.exports().is_empty() {
            return Some(Problem {
                msg: format!("{name} only works inside .NET"),
                help: "build it with `dotnet publish -p:PublishAot=true` and mark its functions with `[UnmanagedCallersOnly(EntryPoint = \"name\")]`".into(),
            });
        }
        (self.machine != own).then(|| Problem {
            msg: format!("{name} is for {}", bits(self.machine)),
            help: format!("Fire needs the one for {}", bits(own)),
        })
    }
}
}
