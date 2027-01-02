//! `fire setup` tells Windows what `.fire` files are. It only writes settings of this user.

#[cfg(windows)]
pub use windows::{add, remove};

#[cfg(not(windows))]
pub fn add() -> Result<String, String> {
    Err("`fire setup` is only for Windows so far".to_string())
}

#[cfg(not(windows))]
pub fn remove() -> Result<String, String> {
    add()
}

#[cfg(windows)]
mod windows {
    use std::ffi::c_void;
    use std::path::{Path, PathBuf};

    const USER: isize = 0x8000_0001_u32 as i32 as isize;
    /// The settings of the user and of all users together.
    const ALL: isize = 0x8000_0000_u32 as i32 as isize;
    const TEXT: u32 = 1;
    const TEXTS: u32 = 2;
    const NOT_THERE: i32 = 2;

    const CLASSES: &str = "Software\\Classes";
    /// The name of this kind of file inside Windows. The extension for VS Code looks for it too.
    const KIND: &str = "Fire.Program";

    /// Editors that know Fire with the extension in `editors/vscode`, by the links that they open.
    const EDITORS: [(&str, &str); 5] = [
        ("vscode", "VS Code"),
        ("antigravity-ide", "Antigravity"),
        ("cursor", "Cursor"),
        ("windsurf", "Windsurf"),
        ("vscodium", "VSCodium"),
    ];

    #[link(name = "advapi32")]
    extern "system" {
        fn RegSetKeyValueW(key: isize, place: *const u16, name: *const u16, kind: u32, data: *const u16, size: u32) -> i32;
        fn RegGetValueW(key: isize, place: *const u16, name: *const u16, kinds: u32, kind: *mut u32, to: *mut u16, size: *mut u32) -> i32;
        fn RegDeleteTreeW(key: isize, place: *const u16) -> i32;
    }

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain([0]).collect()
    }

    fn get(root: isize, place: &str, name: &str) -> Option<String> {
        let mut to = [0; 2048];
        let mut size = size_of_val(&to) as u32;
        let got = unsafe {
            RegGetValueW(root, wide(place).as_ptr(), wide(name).as_ptr(), TEXTS, std::ptr::null_mut(), to.as_mut_ptr(), &mut size)
        };
        (got == 0).then(|| String::from_utf16_lossy(to.split(|c| *c == 0).next().unwrap_or_default()))
    }

    fn set(place: &str, name: &str, value: &str) -> Result<(), String> {
        let data = wide(value);
        let size = size_of_val(&data[..]) as u32;
        match unsafe { RegSetKeyValueW(USER, wide(place).as_ptr(), wide(name).as_ptr(), TEXT, data.as_ptr(), size) } {
            0 => Ok(()),
            code => Err(problem(code)),
        }
    }

    fn delete(place: &str) -> Result<(), String> {
        match unsafe { RegDeleteTreeW(USER, wide(place).as_ptr()) } {
            0 | NOT_THERE => Ok(()),
            code => Err(problem(code)),
        }
    }

    fn problem(code: i32) -> String {
        format!("can't change the settings of Windows: {}", std::io::Error::from_raw_os_error(code))
    }

    /// Lets the Explorer look again, so that the icons change at once.
    fn tell_windows() {
        const KINDS_OF_FILES: i32 = 0x0800_0000;
        if let Some(f) = crate::dll::of_system("shell32.dll", "SHChangeNotify") {
            let notify: unsafe extern "system" fn(i32, u32, *const c_void, *const c_void) = unsafe { std::mem::transmute(f) };
            unsafe { notify(KINDS_OF_FILES, 0, std::ptr::null(), std::ptr::null()) };
        }
    }

    /// Key, name and value. A value without a name is the main one of its key.
    fn settings(fire: &str, editor: &str) -> Vec<(String, &'static str, String)> {
        let kind = |rest: &str| format!("{KIND}{rest}");
        let icon = format!("\"{fire}\",0");
        vec![
            (".fire".into(), "", KIND.into()),
            // The preview of the Explorer shows such files, and the search looks into them.
            (".fire".into(), "PerceivedType", "text".into()),
            (".fire".into(), "Content Type", "text/plain".into()),
            (".fire\\OpenWithProgids".into(), KIND, String::new()),
            (kind(""), "", "Fire program".into()),
            (kind("\\DefaultIcon"), "", icon.clone()),
            // A double click shows the code. It doesn't run it, because the file may come from anyone.
            (kind("\\shell"), "", "open".into()),
            (kind("\\shell\\open\\command"), "", format!("\"{editor}\" \"%1\"")),
            (kind("\\shell\\run"), "", "Run with Fire".into()),
            (kind("\\shell\\run"), "Icon", icon),
            (kind("\\shell\\run\\command"), "", format!("\"{fire}\" run-window \"%1\"")),
        ]
    }

    /// An editor for code if there is one, and otherwise the one of Windows.
    fn editor() -> (PathBuf, &'static str) {
        let known = EDITORS.iter().find_map(|(link, name)| {
            let command = get(ALL, &format!("{link}\\shell\\open\\command"), "")?;
            let program = PathBuf::from(command.strip_prefix('"')?.split('"').next()?);
            // Editors can be gone while their settings are still there.
            program.is_file().then_some((program, *name))
        });
        known.unwrap_or_else(|| (crate::dll::system_folder().join("notepad.exe"), "Notepad"))
    }

    pub fn add() -> Result<String, String> {
        let fire = std::env::current_exe().map_err(|e| format!("can't tell where fire.exe is: {e}"))?;
        let (editor, name) = editor();
        write(CLASSES, &fire, &editor)?;
        tell_windows();
        Ok(format!(
            "Windows now knows .fire files as \"Fire program\", with the Fire icon.\n\
             A double click opens them in {name}. To run one, click it with the right button and\n\
             choose \"Run with Fire\", which Windows 11 has under \"Show more options\".\n\
             \n\
             If you move fire.exe, run `fire setup` again. `fire setup remove` takes it all back."
        ))
    }

    fn write(classes: &str, fire: &Path, editor: &Path) -> Result<(), String> {
        for (key, name, value) in settings(&fire.to_string_lossy(), &editor.to_string_lossy()) {
            set(&format!("{classes}\\{key}"), name, &value)?;
        }
        Ok(())
    }

    pub fn remove() -> Result<String, String> {
        clear(CLASSES)?;
        tell_windows();
        Ok("Windows no longer knows .fire files.".to_string())
    }

    fn clear(classes: &str) -> Result<(), String> {
        let files = format!("{classes}\\.fire");
        // Another program may have taken them over.
        if get(USER, &files, "").as_deref() == Some(KIND) {
            delete(&files)?;
        }
        delete(&format!("{classes}\\{KIND}"))
    }

    #[test]
    fn the_extension_finds_it() {
        let code = include_str!("../editors/vscode/extension.js");
        let key = settings("fire.exe", "").pop().expect("there are some").0;
        assert!(code.contains(&format!("{CLASSES}\\{key}").replace('\\', "\\\\")), "{key}");
    }

    /// In a place of its own, so that the real settings stay as they are.
    #[test]
    fn writes_and_clears() {
        let place = format!("Software\\Fire-test-{}", std::process::id());
        let read = |key: &str, name: &str| get(USER, &format!("{place}\\{key}"), name);
        write(&place, Path::new("C:\\My tools\\fire.exe"), Path::new("C:\\edit.exe")).unwrap();
        assert_eq!(read(".fire", "").unwrap(), KIND);
        assert_eq!(read(KIND, "").unwrap(), "Fire program");
        assert_eq!(read("Fire.Program\\DefaultIcon", "").unwrap(), "\"C:\\My tools\\fire.exe\",0");
        assert_eq!(read("Fire.Program\\shell\\open\\command", "").unwrap(), "\"C:\\edit.exe\" \"%1\"");
        assert_eq!(read("Fire.Program\\shell\\run\\command", "").unwrap(), "\"C:\\My tools\\fire.exe\" run-window \"%1\"");

        clear(&place).unwrap();
        assert_eq!((read(".fire", ""), read(KIND, "")), (None, None));
        clear(&place).unwrap();

        set(&format!("{place}\\.fire"), "", "Other.Program").unwrap();
        clear(&place).unwrap();
        assert_eq!(read(".fire", "").unwrap(), "Other.Program");
        delete(&place).unwrap();
    }
}
