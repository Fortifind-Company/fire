//! Windows with GTK 3 and WebKitGTK. They are only loaded when a program opens a window, so that Fire
//! also runs where they aren't installed, such as on servers.

use super::{icon, is_draft, is_own, keys, remember, remembered, script, Act, Change, Item, Look, Pick, Report};
use std::cell::RefCell;
use std::ffi::{c_char, c_int, c_uint, c_ulong, c_void, CStr, CString};
use std::ptr::{null, null_mut};
use std::sync::OnceLock;

/// Every object of GTK is an address here.
type Obj = *mut c_void;
type Text = *const c_char;
type Call = unsafe extern "C" fn();

/// Declares functions that are looked up when they are needed.
macro_rules! functions {
    ($($name:ident($($arg:ty),*) $(-> $ret:ty)?;)*) => {
        #[allow(non_snake_case)]
        struct Functions { $($name: unsafe extern "C" fn($($arg),*) $(-> $ret)?,)* }

        impl Functions {
            unsafe fn load(library: Obj) -> Result<Functions, String> {
                $(
                    let $name = libc::dlsym(library, concat!(stringify!($name), "\0").as_ptr().cast());
                    if $name.is_null() {
                        return Err(concat!("the installed WebKitGTK has no `", stringify!($name), "`").to_string());
                    }
                )*
                Ok(Functions { $($name: std::mem::transmute::<Obj, unsafe extern "C" fn($($arg),*) $(-> $ret)?>($name),)* })
            }
        }
    };
}

functions! {
    g_free(Obj);
    g_idle_add_full(c_int, unsafe extern "C" fn(Obj) -> c_int, Obj, Obj) -> c_uint;
    g_object_ref_sink(Obj) -> Obj;
    g_object_unref(Obj);
    g_object_set_property(Obj, Text, *const Value);
    g_set_application_name(Text);
    g_set_prgname(Text);
    g_signal_connect_data(Obj, Text, Call, Obj, Obj, c_int) -> c_ulong;
    g_slist_free(*mut List);
    gdk_atom_intern(Text, c_int) -> Obj;
    gdk_pixbuf_loader_close(Obj, *mut Obj) -> c_int;
    gdk_pixbuf_loader_get_pixbuf(Obj) -> Obj;
    gdk_pixbuf_loader_new() -> Obj;
    gdk_pixbuf_loader_write(Obj, *const u8, usize, *mut Obj) -> c_int;
    gtk_accel_group_new() -> Obj;
    gtk_accelerator_parse(Text, *mut c_uint, *mut c_uint);
    gtk_box_new(c_int, c_int) -> Obj;
    gtk_box_pack_start(Obj, Obj, c_int, c_int, c_uint);
    gtk_clipboard_get(Obj) -> Obj;
    gtk_clipboard_set_text(Obj, Text, c_int);
    gtk_clipboard_store(Obj);
    gtk_clipboard_wait_for_text(Obj) -> *mut c_char;
    gtk_container_add(Obj, Obj);
    gtk_dialog_run(Obj) -> c_int;
    gtk_file_chooser_add_filter(Obj, Obj);
    gtk_file_chooser_get_filenames(Obj) -> *mut List;
    gtk_file_chooser_native_new(Text, Obj, c_int, Text, Text) -> Obj;
    gtk_file_chooser_set_current_name(Obj, Text);
    gtk_file_chooser_set_do_overwrite_confirmation(Obj, c_int);
    gtk_file_chooser_set_select_multiple(Obj, c_int);
    gtk_file_filter_add_pattern(Obj, Text);
    gtk_file_filter_new() -> Obj;
    gtk_file_filter_set_name(Obj, Text);
    gtk_init_check(*mut c_int, *mut c_int) -> c_int;
    gtk_main();
    gtk_menu_bar_new() -> Obj;
    gtk_menu_item_new_with_label(Text) -> Obj;
    gtk_menu_item_set_submenu(Obj, Obj);
    gtk_menu_new() -> Obj;
    gtk_menu_popup(Obj, Obj, Obj, Obj, Obj, c_uint, u32);
    gtk_menu_shell_append(Obj, Obj);
    gtk_message_dialog_new(Obj, c_int, c_int, c_int, Text, Text) -> Obj;
    gtk_message_dialog_format_secondary_text(Obj, Text, Text);
    gtk_native_dialog_run(Obj) -> c_int;
    gtk_separator_menu_item_new() -> Obj;
    gtk_settings_get_default() -> Obj;
    gtk_status_icon_is_embedded(Obj) -> c_int;
    gtk_status_icon_new_from_icon_name(Text) -> Obj;
    gtk_status_icon_new_from_pixbuf(Obj) -> Obj;
    gtk_status_icon_position_menu(Obj, *mut c_int, *mut c_int, *mut c_int, Obj);
    gtk_status_icon_set_tooltip_text(Obj, Text);
    gtk_status_icon_set_visible(Obj, c_int);
    gtk_widget_add_accelerator(Obj, Text, Obj, c_uint, c_uint, c_int);
    gtk_widget_destroy(Obj);
    gtk_widget_grab_focus(Obj);
    gtk_widget_hide(Obj);
    gtk_widget_set_size_request(Obj, c_int, c_int);
    gtk_widget_show_all(Obj);
    gtk_window_add_accel_group(Obj, Obj);
    gtk_window_fullscreen(Obj);
    gtk_window_get_size(Obj, *mut c_int, *mut c_int);
    gtk_window_iconify(Obj);
    gtk_window_is_maximized(Obj) -> c_int;
    gtk_window_maximize(Obj);
    gtk_window_new(c_int) -> Obj;
    gtk_window_present(Obj);
    gtk_window_set_default_size(Obj, c_int, c_int);
    gtk_window_set_icon(Obj, Obj);
    gtk_window_set_position(Obj, c_int);
    gtk_window_set_resizable(Obj, c_int);
    gtk_window_set_title(Obj, Text);
    gtk_window_unfullscreen(Obj);
    gtk_window_unmaximize(Obj);
    webkit_hit_test_result_context_is_editable(Obj) -> c_int;
    webkit_hit_test_result_context_is_selection(Obj) -> c_int;
    webkit_navigation_action_get_request(Obj) -> Obj;
    webkit_navigation_policy_decision_get_navigation_action(Obj) -> Obj;
    webkit_policy_decision_ignore(Obj);
    webkit_settings_set_enable_developer_extras(Obj, c_int);
    webkit_uri_request_get_uri(Obj) -> Text;
    webkit_web_view_get_settings(Obj) -> Obj;
    webkit_web_view_get_title(Obj) -> Text;
    webkit_web_view_load_uri(Obj, Text);
    webkit_web_view_new() -> Obj;
    webkit_web_view_reload(Obj);
}

/// Something with a type, as GLib passes it around. Here it is always true or false.
#[repr(C)]
struct Value {
    kind: usize,
    data: [u64; 2],
}

/// A list of GLib.
#[repr(C)]
struct List {
    data: Obj,
    next: *mut List,
}

// Functions can be called from any thread, as far as Rust is concerned.
unsafe impl Send for Functions {}
unsafe impl Sync for Functions {}

static FUNCTIONS: OnceLock<Functions> = OnceLock::new();

fn g() -> &'static Functions {
    FUNCTIONS.get().expect("`start` has loaded them")
}

fn c(text: &str) -> CString {
    CString::new(text.replace('\0', "")).expect("no zero is left")
}

unsafe fn text(t: Text) -> String {
    if t.is_null() { String::new() } else { CStr::from_ptr(t).to_string_lossy().into_owned() }
}

/// What the window has, on the thread that it belongs to.
struct Shown {
    window: Obj,
    view: Obj,
    tray: Option<Obj>,
    look: Look,
    home: String,
    report: Report,
    is_fullscreen: bool,
}

thread_local! {
    static SHOWN: RefCell<Option<Shown>> = const { RefCell::new(None) };
}

/// Nothing of GTK may be called inside, because that can come back here.
fn shown<T>(get: impl FnOnce(&mut Shown) -> T) -> Option<T> {
    SHOWN.with_borrow_mut(|s| s.as_mut().map(get))
}

fn parent() -> Obj {
    shown(|s| s.window).unwrap_or(null_mut())
}

const HELP: &str = "install WebKitGTK: `sudo apt install libwebkit2gtk-4.1-0` on Debian and Ubuntu, `sudo dnf install webkit2gtk4.1` on \
    Fedora, `sudo pacman -S webkit2gtk-4.1` on Arch";

pub fn start() -> Result<(), String> {
    let (out, ready) = std::sync::mpsc::channel();
    let run = move || unsafe {
        let names = [c"libwebkit2gtk-4.1.so.0", c"libwebkit2gtk-4.0.so.37"];
        // For everyone, because the parts of GTK look each other up.
        let library = names.iter().map(|n| libc::dlopen(n.as_ptr(), libc::RTLD_NOW | libc::RTLD_GLOBAL)).find(|l| !l.is_null());
        let Some(library) = library else {
            let _ = out.send(Err(format!("a desktop window needs a library that isn't here; {HELP}")));
            return;
        };
        match Functions::load(library) {
            Ok(f) => drop(FUNCTIONS.set(f)),
            Err(e) => return drop(out.send(Err(format!("{e}; {HELP}")))),
        }
        let name = std::env::current_exe().ok().and_then(|p| Some(p.file_stem()?.to_string_lossy().into_owned()));
        (g().g_set_prgname)(c(name.as_deref().unwrap_or("fire")).into_raw());
        if (g().gtk_init_check)(null_mut(), null_mut()) == 0 {
            return drop(out.send(Err("there is no screen to open a window on".to_string())));
        }
        // Libraries in C should go on writing numbers with a point.
        libc::setlocale(libc::LC_NUMERIC, c"C".as_ptr());
        let _ = out.send(Ok(()));
        (g().gtk_main)();
    };
    std::thread::Builder::new().name("window".into()).stack_size(8 << 20).spawn(run).map_err(|e| format!("can't open a window: {e}"))?;
    ready.recv().unwrap_or(Err("can't open a window".to_string()))
}

type Work = Box<dyn FnOnce() + Send>;

pub fn post(work: Work) {
    unsafe extern "C" fn run(work: Obj) -> c_int {
        let work = *Box::from_raw(work.cast::<Work>());
        work();
        0
    }
    const SOON: c_int = 0;
    unsafe { (g().g_idle_add_full)(SOON, run, Box::into_raw(Box::new(work)).cast(), null_mut()) };
}

/// Calls `f` whenever something happens. Its type depends on what that is.
unsafe fn when(object: Obj, what: &CStr, f: *const c_void, data: Obj) {
    (g().g_signal_connect_data)(object, what.as_ptr(), std::mem::transmute::<*const c_void, Call>(f), data, null_mut(), 0);
}

// ---- menus ----

fn act(act: &Act) {
    unsafe {
        match act {
            Act::Send(message) => run_in_page(&script(message)),
            Act::Line => {}
            Act::Quit => end(),
            Act::Fullscreen => change(Change::Fullscreen),
            Act::Reload => {
                if let Some(view) = shown(|s| s.view) {
                    (g().webkit_web_view_reload)(view);
                }
            }
        }
    }
}

unsafe fn run_in_page(script: &str) {
    let Some(view) = shown(|s| s.view) else { return };
    let script = c(script);
    // The newer way, and the older one that new versions may drop.
    type New = unsafe extern "C" fn(Obj, Text, isize, Text, Text, Obj, Obj, Obj);
    type Old = unsafe extern "C" fn(Obj, Text, Obj, Obj, Obj);
    let new = libc::dlsym(libc::RTLD_DEFAULT, c"webkit_web_view_evaluate_javascript".as_ptr());
    if !new.is_null() {
        std::mem::transmute::<Obj, New>(new)(view, script.as_ptr(), -1, null(), null(), null_mut(), null_mut(), null_mut());
        return;
    }
    let old = libc::dlsym(libc::RTLD_DEFAULT, c"webkit_web_view_run_javascript".as_ptr());
    if !old.is_null() {
        std::mem::transmute::<Obj, Old>(old)(view, script.as_ptr(), null_mut(), null_mut(), null_mut());
    }
}

unsafe fn menu(items: &[Item], accel: Obj) -> Obj {
    unsafe extern "C" fn chosen(_: Obj, what: Obj) {
        // The menu could go away while this runs.
        let what = (*what.cast::<Act>()).clone();
        act(&what);
    }
    let menu = (g().gtk_menu_new)();
    for i in items {
        let item = match i.act {
            Act::Line => (g().gtk_separator_menu_item_new)(),
            _ => (g().gtk_menu_item_new_with_label)(c(&i.words).as_ptr()),
        };
        // There are few menus in a program, and they stay as long as it runs.
        when(item, c"activate", chosen as *const c_void, Box::into_raw(Box::new(i.act.clone())).cast());
        if let (false, Ok(Some(k))) = (accel.is_null(), keys(&i.keys)) {
            let name = match k.key.as_str() {
                "+" => "plus",
                "-" => "minus",
                "," => "comma",
                "." => "period",
                "PageUp" => "Page_Up",
                "PageDown" => "Page_Down",
                "Enter" => "Return",
                "Space" => "space",
                other => other,
            };
            let held = [(k.ctrl, "<Control>"), (k.shift, "<Shift>"), (k.alt, "<Alt>")];
            let held: String = held.iter().filter(|h| h.0).map(|h| h.1).collect();
            let (mut key, mut mods) = (0, 0);
            (g().gtk_accelerator_parse)(c(&format!("{held}{name}")).as_ptr(), &mut key, &mut mods);
            const VISIBLE: c_int = 1;
            if key != 0 {
                (g().gtk_widget_add_accelerator)(item, c"activate".as_ptr(), accel, key, mods, VISIBLE);
            }
        }
        (g().gtk_menu_shell_append)(menu, item);
    }
    menu
}

// ---- the window ----

/// The picture of the program.
unsafe fn picture() -> Option<Obj> {
    let png = icon()?;
    let loader = (g().gdk_pixbuf_loader_new)();
    let good = (g().gdk_pixbuf_loader_write)(loader, png.as_ptr(), png.len(), null_mut()) != 0;
    let good = (g().gdk_pixbuf_loader_close)(loader, null_mut()) != 0 && good;
    // It belongs to the loader, which stays for that reason.
    good.then(|| (g().gdk_pixbuf_loader_get_pixbuf)(loader)).filter(|p| !p.is_null())
}

pub fn open(look: Look, home: String, first: String, report: Report) -> Result<(), String> {
    if SHOWN.with_borrow(Option::is_some) {
        return Err("this program has a window already".to_string());
    }
    unsafe {
        let g = g();
        (g.g_set_application_name)(c(&look.title).as_ptr());
        if look.is_dark {
            const BOOLEAN: usize = 5 << 2;
            let yes = Value { kind: BOOLEAN, data: [1, 0] };
            (g.g_object_set_property)((g.gtk_settings_get_default)(), c"gtk-application-prefer-dark-theme".as_ptr(), &yes);
        }
        let window = (g.gtk_window_new)(0);
        (g.gtk_window_set_title)(window, c(&look.title).as_ptr());
        let (width, height, is_full) = remembered(&look).unwrap_or((look.size.0, look.size.1, false));
        (g.gtk_window_set_default_size)(window, width, height);
        const MIDDLE: c_int = 1;
        (g.gtk_window_set_position)(window, MIDDLE);
        let picture = picture();
        if let Some(p) = picture {
            (g.gtk_window_set_icon)(window, p);
        }

        let column = (g.gtk_box_new)(1, 0);
        (g.gtk_container_add)(window, column);
        if !look.menus.is_empty() {
            let accel = (g.gtk_accel_group_new)();
            (g.gtk_window_add_accel_group)(window, accel);
            let bar = (g.gtk_menu_bar_new)();
            for (name, items) in &look.menus {
                let top = (g.gtk_menu_item_new_with_label)(c(name).as_ptr());
                (g.gtk_menu_item_set_submenu)(top, menu(items, accel));
                (g.gtk_menu_shell_append)(bar, top);
            }
            (g.gtk_box_pack_start)(column, bar, 0, 0, 0);
        }
        let view = (g.webkit_web_view_new)();
        (g.webkit_settings_set_enable_developer_extras)((g.webkit_web_view_get_settings)(view), is_draft() as c_int);
        if look.is_fixed {
            (g.gtk_widget_set_size_request)(view, look.size.0, look.size.1);
            (g.gtk_window_set_resizable)(window, 0);
        } else {
            (g.gtk_widget_set_size_request)(view, look.least.0, look.least.1);
        }
        (g.gtk_box_pack_start)(column, view, 1, 1, 0);

        when(window, c"delete-event", closing as *const c_void, null_mut());
        when(window, c"destroy", destroyed as *const c_void, null_mut());
        when(view, c"notify::title", titled as *const c_void, null_mut());
        when(view, c"decide-policy", leaving as *const c_void, null_mut());
        when(view, c"context-menu", clicked as *const c_void, null_mut());
        when(view, c"web-process-terminated", crashed as *const c_void, null_mut());

        let tray = look.tray.as_ref().map(|items| {
            let tray = match picture {
                Some(p) => (g.gtk_status_icon_new_from_pixbuf)(p),
                None => (g.gtk_status_icon_new_from_icon_name)(c"application-x-executable".as_ptr()),
            };
            (g.gtk_status_icon_set_tooltip_text)(tray, c(&look.title).as_ptr());
            let menu = (g.g_object_ref_sink)(menu(items, null_mut()));
            (g.gtk_widget_show_all)(menu);
            when(tray, c"activate", called as *const c_void, null_mut());
            when(tray, c"popup-menu", asked as *const c_void, menu);
            tray
        });
        SHOWN.set(Some(Shown { window, view, tray, look, home, report, is_fullscreen: false }));
        (g.webkit_web_view_load_uri)(view, c(&first).as_ptr());
        if is_full {
            (g.gtk_window_maximize)(window);
        }
        (g.gtk_widget_show_all)(window);
        (g.gtk_widget_grab_focus)(view);
        (g.gtk_window_present)(window);
    }
    Ok(())
}

/// The person wants to close the window. 1 keeps it.
unsafe extern "C" fn closing(window: Obj, _: Obj, _: Obj) -> c_int {
    let (tray, message) = shown(|s| (s.tray, s.look.on_close.clone())).unwrap_or_default();
    // Without a tray on the screen nobody could open the window again.
    if tray.is_some_and(|t| (g().gtk_status_icon_is_embedded)(t) != 0) {
        (g().gtk_widget_hide)(window);
        return 1;
    }
    if let Some(m) = message {
        run_in_page(&script(&m));
        return 1;
    }
    end();
    1
}

/// Closes the window for good.
unsafe fn end() {
    let Some((window, look, is_fullscreen)) = shown(|s| (s.window, s.look.clone(), s.is_fullscreen)) else { return };
    let (mut width, mut height) = (0, 0);
    (g().gtk_window_get_size)(window, &mut width, &mut height);
    let is_full = (g().gtk_window_is_maximized)(window) != 0;
    if is_full || is_fullscreen {
        // The size that it goes back to is the one from before.
        let (w, h, _) = remembered(&look).unwrap_or((look.size.0, look.size.1, false));
        remember(&look, w, h, is_full);
    } else {
        remember(&look, width, height, false);
    }
    let clipboard = (g().gtk_clipboard_get)((g().gdk_atom_intern)(c"CLIPBOARD".as_ptr(), 0));
    (g().gtk_clipboard_store)(clipboard);
    // What was pressed for this may still be on its way through the window.
    post(Box::new(|| {
        let window = parent();
        if !window.is_null() {
            (g().gtk_widget_destroy)(window);
        }
    }));
}

unsafe extern "C" fn destroyed(_: Obj, _: Obj) {
    if let Some(s) = SHOWN.take() {
        if let Some(t) = s.tray {
            (g().gtk_status_icon_set_visible)(t, 0);
            (g().g_object_unref)(t);
        }
        s.report.closed();
    }
}

/// The window has the title of the page.
unsafe extern "C" fn titled(view: Obj, _: Obj, _: Obj) {
    let title = text((g().webkit_web_view_get_title)(view));
    if !title.is_empty() {
        (g().gtk_window_set_title)(parent(), c(&title).as_ptr());
    }
}

/// Links to other websites open in the browser. 1 means that this is decided here.
unsafe extern "C" fn leaving(_: Obj, decision: Obj, kind: c_int, _: Obj) -> c_int {
    const GOES: c_int = 0;
    const NEW_WINDOW: c_int = 1;
    if !matches!(kind, GOES | NEW_WINDOW) {
        return 0;
    }
    let action = (g().webkit_navigation_policy_decision_get_navigation_action)(decision);
    let address = text((g().webkit_uri_request_get_uri)((g().webkit_navigation_action_get_request)(action)));
    let own = shown(|s| is_own(&address, &s.home)).unwrap_or(true);
    if own && kind == GOES {
        return 0;
    }
    (g().webkit_policy_decision_ignore)(decision);
    if !own {
        super::open_outside(&address);
    }
    1
}

/// A click with the right button. Only texts have something to choose there. 1 shows nothing.
unsafe extern "C" fn clicked(_: Obj, _: Obj, _: Obj, hit: Obj, _: Obj) -> c_int {
    let is_text = (g().webkit_hit_test_result_context_is_editable)(hit) != 0 || (g().webkit_hit_test_result_context_is_selection)(hit) != 0;
    !(is_text || is_draft()) as c_int
}

unsafe extern "C" fn crashed(view: Obj, _: c_int, _: Obj) {
    (g().webkit_web_view_reload)(view);
}

/// A click on the icon in the tray.
unsafe extern "C" fn called(_: Obj, _: Obj) {
    (g().gtk_window_present)(parent());
}

unsafe extern "C" fn asked(tray: Obj, button: c_uint, time: u32, menu: Obj) {
    (g().gtk_menu_popup)(menu, null_mut(), null_mut(), g().gtk_status_icon_position_menu as *const () as Obj, tray, button, time);
}

pub fn change(how: Change) {
    unsafe {
        let window = parent();
        if window.is_null() {
            return;
        }
        match how {
            Change::Minimize => (g().gtk_window_iconify)(window),
            Change::Maximize if (g().gtk_window_is_maximized)(window) != 0 => (g().gtk_window_unmaximize)(window),
            Change::Maximize => (g().gtk_window_maximize)(window),
            Change::Fullscreen => {
                let now = shown(|s| {
                    s.is_fullscreen = !s.is_fullscreen;
                    s.is_fullscreen
                });
                if now == Some(true) { (g().gtk_window_fullscreen)(window) } else { (g().gtk_window_unfullscreen)(window) }
            }
            Change::Close => end(),
        }
    }
}

// ---- dialogs and the rest ----

pub fn pick(how: Pick, title: &str, kinds: &[String], name: &str) -> Vec<String> {
    unsafe {
        let g = g();
        let action = match how {
            Pick::File | Pick::Files => 0,
            Pick::Save => 1,
            Pick::Folder => 2,
        };
        let dialog = (g.gtk_file_chooser_native_new)(c(title).as_ptr(), parent(), action, null(), null());
        (g.gtk_file_chooser_set_select_multiple)(dialog, (how == Pick::Files) as c_int);
        if how == Pick::Save {
            (g.gtk_file_chooser_set_do_overwrite_confirmation)(dialog, 1);
            (g.gtk_file_chooser_set_current_name)(dialog, c(name).as_ptr());
        }
        if !kinds.is_empty() {
            let filter = (g.gtk_file_filter_new)();
            let patterns: Vec<String> = kinds.iter().map(|k| format!("*.{k}")).collect();
            (g.gtk_file_filter_set_name)(filter, c(&patterns.join(", ")).as_ptr());
            for p in patterns {
                // `PHOTO.PNG` is a picture too.
                let any: String = p.chars().map(|ch| if ch.is_ascii_alphabetic() { format!("[{}{}]", ch.to_ascii_lowercase(), ch.to_ascii_uppercase()) } else { ch.to_string() }).collect();
                (g.gtk_file_filter_add_pattern)(filter, c(&any).as_ptr());
            }
            (g.gtk_file_chooser_add_filter)(dialog, filter);
        }
        const ACCEPTED: c_int = -3;
        let mut out = vec![];
        if (g.gtk_native_dialog_run)(dialog) == ACCEPTED {
            let all = (g.gtk_file_chooser_get_filenames)(dialog);
            let mut at = all;
            while let Some(item) = at.as_ref() {
                out.push(text(item.data.cast()));
                (g.g_free)(item.data);
                at = item.next;
            }
            (g.g_slist_free)(all);
        }
        (g.g_object_unref)(dialog);
        out
    }
}

pub fn say(title: &str, words: &str, is_question: bool) -> bool {
    const MODAL: c_int = 1;
    const YES: c_int = -8;
    let (kind, buttons) = if is_question { (2, 4) } else { (0, 1) };
    unsafe {
        let dialog = (g().gtk_message_dialog_new)(parent(), MODAL, kind, buttons, c"%s".as_ptr(), c(title).as_ptr());
        (g().gtk_message_dialog_format_secondary_text)(dialog, c"%s".as_ptr(), c(words).as_ptr());
        let answer = (g().gtk_dialog_run)(dialog);
        (g().gtk_widget_destroy)(dialog);
        answer == YES
    }
}

/// On a thread of its own, because it can take long when nothing on this computer shows notes.
pub fn notify(title: &str, words: &str) {
    let name = shown(|s| s.look.title.clone()).unwrap_or("Fire".to_string());
    // What shows it may read HTML in the text.
    let words = words.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
    let (name, title, words) = (c(&name), c(title), c(&words));
    std::thread::spawn(move || unsafe {
        static ONE: std::sync::Mutex<()> = std::sync::Mutex::new(());
        let _one = ONE.lock();
        let library = libc::dlopen(c"libnotify.so.4".as_ptr(), libc::RTLD_NOW);
        if library.is_null() {
            let show = |t: &CString| t.to_string_lossy().into_owned();
            let _ = std::process::Command::new("notify-send").args(["-a", &show(&name), "--", &show(&title), &show(&words)]).status();
            return;
        }
        let find = |n: &CStr| libc::dlsym(library, n.as_ptr());
        let (init, new, show) = (find(c"notify_init"), find(c"notify_notification_new"), find(c"notify_notification_show"));
        if init.is_null() || new.is_null() || show.is_null() {
            return;
        }
        let init: unsafe extern "C" fn(Text) -> c_int = std::mem::transmute(init);
        let new: unsafe extern "C" fn(Text, Text, Text) -> Obj = std::mem::transmute(new);
        let show: unsafe extern "C" fn(Obj, *mut Obj) -> c_int = std::mem::transmute(show);
        init(name.as_ptr());
        show(new(title.as_ptr(), words.as_ptr(), null()), null_mut());
    });
}

unsafe fn clipboard() -> Obj {
    (g().gtk_clipboard_get)((g().gdk_atom_intern)(c"CLIPBOARD".as_ptr(), 0))
}

pub fn copy(words: &str) {
    unsafe { (g().gtk_clipboard_set_text)(clipboard(), c(words).as_ptr(), -1) }
}

pub fn paste() -> Option<String> {
    unsafe {
        let words = (g().gtk_clipboard_wait_for_text)(clipboard());
        (!words.is_null()).then(|| {
            let out = text(words);
            (g().g_free)(words.cast());
            out
        })
    }
}
