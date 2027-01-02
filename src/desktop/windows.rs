//! Windows of Windows, with WebView2 for the page. That is part of Windows 11, and Windows 10 got it
//! with an update.

use super::{folder, icon, is_draft, is_own, keys, plain_name, remember, remembered, script, Act, Change, Item, Keys, Look, Pick, Report};
use std::cell::{Cell, RefCell};
use std::path::Path;
use std::sync::atomic::{AtomicIsize, Ordering};
use webview2_com::Microsoft::Web::WebView2::Win32::*;
use webview2_com::{
    AcceleratorKeyPressedEventHandler, ContextMenuRequestedEventHandler, CreateCoreWebView2ControllerCompletedHandler,
    CreateCoreWebView2EnvironmentCompletedHandler, DocumentTitleChangedEventHandler, ExecuteScriptCompletedHandler,
    NavigationStartingEventHandler, NewWindowRequestedEventHandler, ProcessFailedEventHandler,
};
use windows::core::{w, Interface, BOOL, HSTRING, PCWSTR, PWSTR};
use windows::Win32::Foundation::{GlobalFree, HANDLE, HGLOBAL, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM};
use windows::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWINDOWATTRIBUTE};
use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, GetStockObject, MonitorFromWindow, BLACK_BRUSH, HBRUSH, MONITORINFO, MONITOR_DEFAULTTONEAREST, WHITE_BRUSH};
use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CoTaskMemFree, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED};
use windows::Win32::System::DataExchange::{CloseClipboard, EmptyClipboard, GetClipboardData, OpenClipboard, SetClipboardData};
use windows::Win32::System::LibraryLoader::{BeginUpdateResourceW, EndUpdateResourceW, GetModuleHandleW, UpdateResourceW};
use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock, GMEM_MOVEABLE};
use windows::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD};
use windows::Win32::UI::HiDpi::{GetDpiForWindow, SetThreadDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetKeyState, VIRTUAL_KEY, VK_CONTROL, VK_MENU, VK_SHIFT};
use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
use windows::Win32::UI::Shell::{
    FileOpenDialog, FileSaveDialog, IFileDialog, IFileOpenDialog, IFileSaveDialog, IShellItem, SetCurrentProcessExplicitAppUserModelID,
    Shell_NotifyIconW, FOS_ALLOWMULTISELECT, FOS_FILEMUSTEXIST, FOS_FORCEFILESYSTEM, FOS_OVERWRITEPROMPT, FOS_PICKFOLDERS, NIF_ICON, NIF_INFO,
    NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY, NOTIFYICONDATAW, SIGDN_FILESYSPATH,
};
use windows::Win32::UI::WindowsAndMessaging::*;

/// A piece of work for the thread with the window.
const WORK: u32 = WM_APP;
/// Something happened to the icon in the tray.
const TRAY: u32 = WM_APP + 1;
/// The numbers of the commands in menus start here.
const FIRST: usize = 100;

/// The window that gets `WORK`. Nobody sees it, and it is there as long as the program runs.
static WORKER: AtomicIsize = AtomicIsize::new(0);

struct Shown {
    window: HWND,
    /// Comes a little later than the window.
    page: Option<(ICoreWebView2Controller, ICoreWebView2)>,
    acts: Vec<Act>,
    shortcuts: Vec<(Keys, usize)>,
    look: Look,
    home: String,
    report: Report,
    tray: Option<HMENU>,
    /// The style and place from before the whole screen was used.
    before: Option<(isize, WINDOWPLACEMENT)>,
}

thread_local! {
    static SHOWN: RefCell<Option<Shown>> = const { RefCell::new(None) };
    static PICTURE: Cell<HICON> = const { Cell::new(HICON(std::ptr::null_mut())) };
}

/// Nothing of Windows may be called inside, because that can come back here.
fn shown<T>(get: impl FnOnce(&mut Shown) -> T) -> Option<T> {
    SHOWN.try_with(|s| s.borrow_mut().as_mut().map(get)).ok().flatten()
}

fn parent() -> Option<HWND> {
    shown(|s| s.window)
}

fn page() -> Option<(ICoreWebView2Controller, ICoreWebView2)> {
    shown(|s| s.page.clone()).flatten()
}

fn wide(text: &str) -> HSTRING {
    HSTRING::from(text.replace('\0', ""))
}

/// Takes a text that Windows made.
unsafe fn taken(text: PWSTR) -> String {
    if text.is_null() {
        return String::new();
    }
    let out = String::from_utf16_lossy(text.as_wide());
    CoTaskMemFree(Some(text.as_ptr().cast()));
    out
}

pub fn start() -> Result<(), String> {
    let (out, ready) = std::sync::mpsc::channel();
    let run = move || unsafe {
        // Sharp on every screen, and only for the windows of this thread.
        SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        new_looks();
        let Ok(module) = GetModuleHandleW(None) else { return };
        if let Some(png) = icon() {
            if let Ok(i) = CreateIconFromResourceEx(png, true, 0x0003_0000, 0, 0, LR_DEFAULTSIZE) {
                PICTURE.set(i);
            }
        }
        let class = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(happened),
            hInstance: module.into(),
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            hIcon: picture(),
            hbrBackground: HBRUSH(GetStockObject(if is_dark() { BLACK_BRUSH } else { WHITE_BRUSH }).0),
            lpszClassName: w!("Fire"),
            ..Default::default()
        };
        RegisterClassExW(&class);
        let worker = CreateWindowExW(WINDOW_EX_STYLE(0), w!("Fire"), None, WINDOW_STYLE(0), 0, 0, 0, 0, Some(HWND_MESSAGE), None, None, None);
        match worker {
            Ok(w) => WORKER.store(w.0 as isize, Ordering::Release),
            Err(e) => return drop(out.send(Err(format!("can't open a window: {e}")))),
        }
        let _ = out.send(Ok(()));
        let mut m = MSG::default();
        while GetMessageW(&mut m, None, 0, 0).0 > 0 {
            if matches!(m.message, WM_KEYDOWN | WM_SYSKEYDOWN) && shortcut(m.wParam.0 as u16) {
                continue;
            }
            let _ = TranslateMessage(&m);
            DispatchMessageW(&m);
        }
    };
    std::thread::Builder::new().name("window".into()).stack_size(8 << 20).spawn(run).map_err(|e| format!("can't open a window: {e}"))?;
    ready.recv().unwrap_or(Err("can't open a window".to_string()))
}

/// Buttons as they look since Windows XP. A program without a manifest gets the old ones, but the
/// manifest of a library that every Windows has can stand in.
unsafe fn new_looks() {
    use windows::Win32::System::ApplicationInstallationAndServicing::{ActivateActCtx, CreateActCtxW, ACTCTXW};
    use windows::Win32::System::SystemInformation::GetSystemDirectoryW;
    let mut system = [0; 300];
    if GetSystemDirectoryW(Some(&mut system)) == 0 {
        return;
    }
    const HAS_FOLDER: u32 = 4;
    const HAS_NUMBER: u32 = 8;
    let context = ACTCTXW {
        cbSize: size_of::<ACTCTXW>() as u32,
        dwFlags: HAS_FOLDER | HAS_NUMBER,
        lpSource: w!("shell32.dll"),
        lpAssemblyDirectory: PCWSTR(system.as_ptr()),
        lpResourceName: PCWSTR(124 as *const u16),
        ..Default::default()
    };
    if let Ok(context) = CreateActCtxW(&context) {
        let mut cookie = 0;
        let _ = ActivateActCtx(Some(context), &mut cookie);
    }
}

fn picture() -> HICON {
    let own = PICTURE.get();
    if !own.is_invalid() {
        return own;
    }
    // The one that Fire has itself, or else the one of Windows.
    const FIRST_ICON: PCWSTR = PCWSTR(1 as *const u16);
    unsafe {
        let module = GetModuleHandleW(None).unwrap_or_default();
        LoadIconW(Some(module.into()), FIRST_ICON).or_else(|_| LoadIconW(None, IDI_APPLICATION)).unwrap_or_default()
    }
}

/// Whether the person likes dark windows.
fn is_dark() -> bool {
    let (mut light, mut size) = (1u32, 4u32);
    let place = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize");
    unsafe {
        let _ = RegGetValueW(HKEY_CURRENT_USER, place, w!("AppsUseLightTheme"), RRF_RT_REG_DWORD, None, Some((&raw mut light).cast()), Some(&mut size));
    }
    light == 0
}

type Work = Box<dyn FnOnce() + Send>;

pub fn post(work: Work) {
    let worker = HWND(WORKER.load(Ordering::Acquire) as *mut _);
    let work = Box::into_raw(Box::new(work));
    unsafe {
        if PostMessageW(Some(worker), WORK, WPARAM(0), LPARAM(work as isize)).is_err() {
            drop(Box::from_raw(work));
        }
    }
}

// ---- what happens to the window ----

unsafe extern "system" fn happened(window: HWND, what: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    let done = LRESULT(0);
    match what {
        WORK if window.0 as isize == WORKER.load(Ordering::Acquire) => {
            let work = *Box::from_raw(l.0 as *mut Work);
            work();
            return done;
        }
        WM_SIZE => {
            fit(window);
            return done;
        }
        WM_MOVE => {
            if let Some((c, _)) = page() {
                let _ = c.NotifyParentWindowPositionChanged();
            }
        }
        WM_SETFOCUS => {
            if let Some((c, _)) = page() {
                let _ = c.MoveFocus(COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC);
            }
            return done;
        }
        WM_GETMINMAXINFO => {
            if let Some((width, height)) = shown(|s| s.look.least) {
                let size = outside(window, width, height);
                (*(l.0 as *mut MINMAXINFO)).ptMinTrackSize = POINT { x: size.cx, y: size.cy };
                return done;
            }
        }
        WM_DPICHANGED => {
            let r = *(l.0 as *const RECT);
            let _ = SetWindowPos(window, None, r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOZORDER | SWP_NOACTIVATE);
            return done;
        }
        // The high part is 0 for a menu.
        WM_COMMAND if w.0 >> 16 == 0 => {
            if let Some(a) = shown(|s| s.acts.get((w.0 & 0xFFFF).wrapping_sub(FIRST)).cloned()).flatten() {
                act(&a);
                return done;
            }
        }
        TRAY => {
            match l.0 as u32 & 0xFFFF {
                WM_LBUTTONUP => come_back(window),
                WM_RBUTTONUP => {
                    if let Some(menu) = shown(|s| s.tray).flatten() {
                        let mut at = POINT::default();
                        let _ = GetCursorPos(&mut at);
                        // Without this the menu would stay after a click next to it.
                        let _ = SetForegroundWindow(window);
                        let _ = TrackPopupMenu(menu, TPM_RIGHTBUTTON, at.x, at.y, None, window, None);
                    }
                }
                _ => {}
            }
            return done;
        }
        WM_CLOSE => {
            let (has_tray, message) = shown(|s| (s.tray.is_some(), s.look.on_close.clone())).unwrap_or_default();
            if has_tray {
                let _ = ShowWindow(window, SW_HIDE);
            } else if let Some(m) = message.filter(|_| page().is_some()) {
                act(&Act::Send(m));
            } else {
                end();
            }
            return done;
        }
        // Windows is being shut down.
        WM_ENDSESSION if w.0 != 0 => end(),
        WM_DESTROY => {
            if let Some(s) = SHOWN.take() {
                if s.tray.is_some() {
                    let _ = Shell_NotifyIconW(NIM_DELETE, &note(window));
                }
                if let Some((c, _)) = s.page {
                    let _ = c.Close();
                }
                s.report.closed();
            }
            return done;
        }
        _ => {}
    }
    DefWindowProcW(window, what, w, l)
}

unsafe fn come_back(window: HWND) {
    let _ = ShowWindow(window, if IsIconic(window).as_bool() { SW_RESTORE } else { SW_SHOW });
    let _ = SetForegroundWindow(window);
}

/// Gives the page all the room.
unsafe fn fit(window: HWND) {
    let Some((c, _)) = page() else { return };
    let mut r = RECT::default();
    let _ = GetClientRect(window, &mut r);
    let _ = c.SetBounds(r);
}

/// The size with everything around it, for a page of this size.
unsafe fn outside(window: HWND, width: i32, height: i32) -> SIZE {
    use windows::Win32::UI::HiDpi::AdjustWindowRectExForDpi;
    let dpi = GetDpiForWindow(window).max(96);
    let big = |n: i32| (n as i64 * dpi as i64 / 96) as i32;
    let mut r = RECT { left: 0, top: 0, right: big(width), bottom: big(height) };
    let style = WINDOW_STYLE(GetWindowLongPtrW(window, GWL_STYLE) as u32);
    let _ = AdjustWindowRectExForDpi(&mut r, style, !GetMenu(window).is_invalid(), WINDOW_EX_STYLE(0), dpi);
    SIZE { cx: r.right - r.left, cy: r.bottom - r.top }
}

fn act(act: &Act) {
    unsafe {
        match act {
            Act::Send(message) => {
                if let Some((_, view)) = page() {
                    let done = ExecuteScriptCompletedHandler::create(Box::new(|_, _| Ok(())));
                    let _ = view.ExecuteScript(&wide(&script(message)), &done);
                }
            }
            Act::Line => {}
            Act::Quit => end(),
            Act::Fullscreen => change(Change::Fullscreen),
            Act::Reload => {
                if let Some((_, view)) = page() {
                    let _ = view.Reload();
                }
            }
        }
    }
}

/// Closes the window for good.
unsafe fn end() {
    let Some((window, look, before)) = shown(|s| (s.window, s.look.clone(), s.before)) else { return };
    let mut place = WINDOWPLACEMENT { length: size_of::<WINDOWPLACEMENT>() as u32, ..Default::default() };
    if let Some((_, p)) = before {
        place = p;
    } else {
        let _ = GetWindowPlacement(window, &mut place);
    }
    // The inside, in units that don't depend on the screen.
    let (r, around) = (place.rcNormalPosition, outside(window, 0, 0));
    let dpi = GetDpiForWindow(window).max(96) as i32;
    remember(&look, (r.right - r.left - around.cx) * 96 / dpi, (r.bottom - r.top - around.cy) * 96 / dpi, place.showCmd == SW_SHOWMAXIMIZED.0 as u32);
    let _ = DestroyWindow(window);
}

// ---- menus and shortcuts ----

unsafe fn menu(menu: HMENU, items: &[Item], acts: &mut Vec<Act>, shortcuts: &mut Vec<(Keys, usize)>) {
    for i in items {
        if i.act == Act::Line {
            let _ = AppendMenuW(menu, MF_SEPARATOR, 0, None);
            continue;
        }
        if let Ok(Some(k)) = keys(&i.keys) {
            shortcuts.push((k, acts.len()));
        }
        // `&` would underline the letter after it, and the part after a tab is on the right.
        let words = i.words.replace('&', "&&").replace('\t', " ");
        let words = if i.keys.is_empty() { words } else { format!("{words}\t{}", i.keys) };
        let _ = AppendMenuW(menu, MF_STRING, FIRST + acts.len(), &wide(&words));
        acts.push(i.act.clone());
    }
}

/// The number that Windows has for a key.
fn number(key: &str) -> u16 {
    match key {
        "Delete" => 0x2E,
        "Insert" => 0x2D,
        "Home" => 0x24,
        "End" => 0x23,
        "PageUp" => 0x21,
        "PageDown" => 0x22,
        "Left" => 0x25,
        "Up" => 0x26,
        "Right" => 0x27,
        "Down" => 0x28,
        "Enter" => 0x0D,
        "Escape" => 0x1B,
        "Space" => 0x20,
        "+" => 0xBB,
        "," => 0xBC,
        "-" => 0xBD,
        "." => 0xBE,
        k => match k.strip_prefix('F').and_then(|n| n.parse::<u16>().ok()) {
            Some(n) => 0x6F + n,
            None => k.as_bytes()[0] as u16,
        },
    }
}

/// Does what belongs to this key and the ones that are held, if anything.
fn shortcut(key: u16) -> bool {
    let held = |k: VIRTUAL_KEY| unsafe { GetKeyState(k.0 as i32) } < 0;
    let (ctrl, shift, alt) = (held(VK_CONTROL), held(VK_SHIFT), held(VK_MENU));
    let found = shown(|s| {
        let fits = |k: &Keys| number(&k.key) == key && (k.ctrl, k.shift, k.alt) == (ctrl, shift, alt);
        s.shortcuts.iter().find(|(k, _)| fits(k)).map(|(_, i)| s.acts[*i].clone())
    });
    let Some(Some(a)) = found else { return false };
    // The page is in the middle of telling about the key, so this waits until it is done.
    unsafe { later(a) };
    true
}

unsafe fn later(a: Act) {
    post(Box::new(move || act(&a)));
}

// ---- opening ----

pub fn open(look: Look, home: String, first: String, report: Report) -> Result<(), String> {
    if SHOWN.with_borrow(Option::is_some) {
        return Err("this program has a window already".to_string());
    }
    unsafe {
        // Its own place in the bar at the bottom, and not one together with other programs by Fire.
        let _ = SetCurrentProcessExplicitAppUserModelID(&wide(&format!("Fire.{}", plain_name(&look.title))));
        let (mut acts, mut shortcuts) = (vec![], vec![]);
        let bar = if look.menus.is_empty() { None } else { CreateMenu().ok() };
        if let Some(bar) = bar {
            for (name, items) in &look.menus {
                let Ok(inside) = CreatePopupMenu() else { continue };
                menu(inside, items, &mut acts, &mut shortcuts);
                let _ = AppendMenuW(bar, MF_POPUP, inside.0 as usize, &wide(&name.replace('&', "&&")));
            }
        }
        let tray = look.tray.as_ref().and_then(|items| {
            let inside = CreatePopupMenu().ok()?;
            menu(inside, items, &mut acts, &mut vec![]);
            Some(inside)
        });
        let (width, height, is_full) = remembered(&look).unwrap_or((look.size.0, look.size.1, false));
        let style = if look.is_fixed { WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX } else { WS_OVERLAPPEDWINDOW };
        let window = CreateWindowExW(
            WINDOW_EX_STYLE(0), w!("Fire"), &wide(&look.title), style, CW_USEDEFAULT, CW_USEDEFAULT, width, height, None, bar, None, None,
        );
        let window = window.map_err(|e| format!("can't open a window: {e}"))?;
        let size = outside(window, width, height);
        let (x, y) = middle(window, size);
        let _ = SetWindowPos(window, None, x, y, size.cx, size.cy, SWP_NOZORDER | SWP_NOACTIVATE);
        const DARK_TITLE: DWMWINDOWATTRIBUTE = DWMWINDOWATTRIBUTE(20);
        let dark = BOOL::from(look.is_dark || is_dark());
        let _ = DwmSetWindowAttribute(window, DARK_TITLE, (&raw const dark).cast(), 4);

        let data = folder().map(|f| f.join(plain_name(&look.title))).unwrap_or_else(|| std::env::temp_dir().join("Fire"));
        if tray.is_some() {
            let mut n = note(window);
            n.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP;
            put(&mut n.szTip, &look.title);
            let _ = Shell_NotifyIconW(NIM_ADD, &n);
        }
        SHOWN.set(Some(Shown { window, page: None, acts, shortcuts, look, home, report, tray, before: None }));
        let _ = ShowWindow(window, if is_full { SW_SHOWMAXIMIZED } else { SW_SHOWNORMAL });
        let _ = SetForegroundWindow(window);
        show_page(window, &data, first);
    }
    Ok(())
}

unsafe fn middle(window: HWND, size: SIZE) -> (i32, i32) {
    let mut m = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
    if !GetMonitorInfoW(MonitorFromWindow(window, MONITOR_DEFAULTTONEAREST), &mut m).as_bool() {
        return (0, 0);
    }
    let r = m.rcWork;
    ((r.left + (r.right - r.left - size.cx) / 2).max(r.left), (r.top + (r.bottom - r.top - size.cy) / 2).max(r.top))
}

/// The page comes in two steps, and the window can be used in between. If one fails, the window
/// closes and the program hears why.
unsafe fn show_page(window: HWND, data: &Path, first: String) {
    let second = CreateCoreWebView2EnvironmentCompletedHandler::create(Box::new(move |result, environment| {
        let environment = match result.map(|_| environment) {
            Ok(Some(e)) => e,
            other => {
                no_page(window, other.err());
                return Ok(());
            }
        };
        let third = CreateCoreWebView2ControllerCompletedHandler::create(Box::new(move |result, controller| {
            // The person may have closed the window by now.
            if parent() != Some(window) {
                return Ok(());
            }
            let made = match result.map(|_| controller) {
                Ok(Some(c)) => unsafe { prepare(window, c, &first) },
                Ok(None) => Err(windows::core::Error::empty()),
                Err(e) => Err(e),
            };
            if let Err(e) = made {
                no_page(window, Some(e));
            }
            Ok(())
        }));
        unsafe { environment.CreateCoreWebView2Controller(window, &third) }
    }));
    let data = HSTRING::from(data.as_os_str());
    if let Err(e) = CreateCoreWebView2EnvironmentWithOptions(PCWSTR::null(), &data, None, &second) {
        no_page(window, Some(e));
    }
}

fn no_page(window: HWND, error: Option<windows::core::Error>) {
    const NOT_FOUND: i32 = 0x8007_0002_u32 as i32;
    let why = match error {
        Some(e) if e.code().0 != NOT_FOUND => format!("Microsoft Edge WebView2, which draws the window, doesn't start: {} ({:#x})", e.message(), e.code().0),
        _ => "the window needs Microsoft Edge WebView2, which is missing on this computer; get it from https://go.microsoft.com/fwlink/p/?LinkId=2124703".to_string(),
    };
    if let Some(r) = shown(|s| s.report.clone()) {
        r.failed(why);
    }
    unsafe {
        let _ = DestroyWindow(window);
    }
}

unsafe fn prepare(window: HWND, controller: ICoreWebView2Controller, first: &str) -> windows::core::Result<()> {
    let view = controller.CoreWebView2()?;
    let mut token = 0;
    let settings = view.Settings()?;
    settings.SetAreDevToolsEnabled(is_draft())?;
    settings.SetIsStatusBarEnabled(false)?;
    // Keys such as F5 and Ctrl+P belong to the app. Copying and the like still work.
    if let Ok(s) = settings.cast::<ICoreWebView2Settings3>() {
        s.SetAreBrowserAcceleratorKeysEnabled(is_draft())?;
    }

    view.add_DocumentTitleChanged(
        &DocumentTitleChangedEventHandler::create(Box::new(move |view, _| {
            let mut title = PWSTR::null();
            if let Some(v) = view {
                unsafe { v.DocumentTitle(&mut title)? };
            }
            let title = unsafe { taken(title) };
            if !title.is_empty() {
                unsafe { SetWindowTextW(window, &wide(&title))? };
            }
            Ok(())
        })),
        &mut token,
    )?;
    // Links to other websites open in the browser.
    view.add_NavigationStarting(
        &NavigationStartingEventHandler::create(Box::new(|_, args| {
            let Some(args) = args else { return Ok(()) };
            let mut address = PWSTR::null();
            unsafe { args.Uri(&mut address)? };
            let address = unsafe { taken(address) };
            if !shown(|s| is_own(&address, &s.home)).unwrap_or(true) {
                unsafe { args.SetCancel(true)? };
                super::open_outside(&address);
            }
            Ok(())
        })),
        &mut token,
    )?;
    view.add_NewWindowRequested(
        &NewWindowRequestedEventHandler::create(Box::new(|_, args| {
            let Some(args) = args else { return Ok(()) };
            let mut address = PWSTR::null();
            unsafe {
                args.Uri(&mut address)?;
                args.SetHandled(true)?;
            }
            let address = unsafe { taken(address) };
            if !shown(|s| is_own(&address, &s.home)).unwrap_or(true) {
                super::open_outside(&address);
            }
            Ok(())
        })),
        &mut token,
    )?;
    view.add_ProcessFailed(
        &ProcessFailedEventHandler::create(Box::new(|view, _| {
            if let Some(v) = view {
                let _ = unsafe { v.Reload() };
            }
            Ok(())
        })),
        &mut token,
    )?;
    // With the right button, only texts have something to choose.
    if let (Ok(v), false) = (view.cast::<ICoreWebView2_11>(), is_draft()) {
        v.add_ContextMenuRequested(
            &ContextMenuRequestedEventHandler::create(Box::new(|_, args| {
                let Some(args) = args else { return Ok(()) };
                let (mut edits, mut selects) = (BOOL(0), BOOL(0));
                unsafe {
                    let what = args.ContextMenuTarget()?;
                    what.IsEditable(&mut edits)?;
                    what.HasSelection(&mut selects)?;
                    if !edits.as_bool() && !selects.as_bool() {
                        args.SetHandled(true)?;
                    }
                }
                Ok(())
            })),
            &mut token,
        )?;
    }
    controller.add_AcceleratorKeyPressed(
        &AcceleratorKeyPressedEventHandler::create(Box::new(|_, args| {
            let Some(args) = args else { return Ok(()) };
            let (mut kind, mut key) = (COREWEBVIEW2_KEY_EVENT_KIND::default(), 0);
            unsafe {
                args.KeyEventKind(&mut kind)?;
                args.VirtualKey(&mut key)?;
                let goes_down = [COREWEBVIEW2_KEY_EVENT_KIND_KEY_DOWN, COREWEBVIEW2_KEY_EVENT_KIND_SYSTEM_KEY_DOWN].contains(&kind);
                if goes_down && shortcut(key as u16) {
                    args.SetHandled(true)?;
                }
            }
            Ok(())
        })),
        &mut token,
    )?;

    view.Navigate(&wide(first))?;
    shown(|s| s.page = Some((controller.clone(), view)));
    controller.SetIsVisible(true)?;
    fit(window);
    controller.MoveFocus(COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC)
}

pub fn change(how: Change) {
    unsafe {
        let Some(window) = parent() else { return };
        match how {
            Change::Minimize => {
                let _ = ShowWindow(window, SW_MINIMIZE);
            }
            Change::Maximize => {
                let _ = ShowWindow(window, if IsZoomed(window).as_bool() { SW_RESTORE } else { SW_MAXIMIZE });
            }
            Change::Fullscreen => fullscreen(window),
            Change::Close => end(),
        }
    }
}

unsafe fn fullscreen(window: HWND) {
    if let Some((style, place)) = shown(|s| s.before.take()).flatten() {
        SetWindowLongPtrW(window, GWL_STYLE, style);
        let _ = SetWindowPlacement(window, &place);
        let _ = SetWindowPos(window, None, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_FRAMECHANGED);
        return;
    }
    let mut place = WINDOWPLACEMENT { length: size_of::<WINDOWPLACEMENT>() as u32, ..Default::default() };
    let mut m = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
    if GetWindowPlacement(window, &mut place).is_err() || !GetMonitorInfoW(MonitorFromWindow(window, MONITOR_DEFAULTTONEAREST), &mut m).as_bool() {
        return;
    }
    let style = GetWindowLongPtrW(window, GWL_STYLE);
    shown(|s| s.before = Some((style, place)));
    SetWindowLongPtrW(window, GWL_STYLE, style & !(WS_OVERLAPPEDWINDOW.0 as isize));
    let r = m.rcMonitor;
    let _ = SetWindowPos(window, Some(HWND_TOP), r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_FRAMECHANGED);
}

// ---- dialogs and the rest ----

pub fn pick(how: Pick, title: &str, kinds: &[String], name: &str) -> Vec<String> {
    unsafe { picked(how, title, kinds, name) }.unwrap_or_default()
}

/// Closing the dialog is an error here.
unsafe fn picked(how: Pick, title: &str, kinds: &[String], name: &str) -> windows::core::Result<Vec<String>> {
    let dialog: IFileDialog = match how {
        Pick::Save => CoCreateInstance::<_, IFileSaveDialog>(&FileSaveDialog, None, CLSCTX_INPROC_SERVER)?.cast()?,
        _ => CoCreateInstance::<_, IFileOpenDialog>(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)?.cast()?,
    };
    let more = match how {
        Pick::File => FOS_FILEMUSTEXIST,
        Pick::Files => FOS_FILEMUSTEXIST | FOS_ALLOWMULTISELECT,
        Pick::Folder => FOS_PICKFOLDERS,
        Pick::Save => FOS_OVERWRITEPROMPT,
    };
    dialog.SetOptions(dialog.GetOptions()? | more | FOS_FORCEFILESYSTEM)?;
    dialog.SetTitle(&wide(title))?;
    let patterns = wide(&kinds.iter().map(|k| format!("*.{k}")).collect::<Vec<_>>().join(";"));
    if !kinds.is_empty() {
        dialog.SetFileTypes(&[COMDLG_FILTERSPEC { pszName: PCWSTR(patterns.as_ptr()), pszSpec: PCWSTR(patterns.as_ptr()) }])?;
    }
    if how == Pick::Save {
        dialog.SetFileName(&wide(name))?;
        if let Some(k) = kinds.first() {
            dialog.SetDefaultExtension(&wide(k))?;
        }
    }
    dialog.Show(parent())?;
    let path = |item: IShellItem| item.GetDisplayName(SIGDN_FILESYSPATH).map(|p| taken(p));
    if how != Pick::Files {
        return Ok(vec![path(dialog.GetResult()?)?]);
    }
    let all = dialog.cast::<IFileOpenDialog>()?.GetResults()?;
    (0..all.GetCount()?).map(|i| path(all.GetItemAt(i)?)).collect()
}

pub fn say(title: &str, words: &str, is_question: bool) -> bool {
    let kind = if is_question { MB_YESNO | MB_ICONQUESTION } else { MB_OK | MB_ICONINFORMATION };
    unsafe { MessageBoxW(parent(), &wide(words), &wide(title), kind | MB_SETFOREGROUND) == IDYES }
}

/// As much of the text as there is room for.
fn put(to: &mut [u16], text: &str) {
    let mut at = 0;
    for c in text.chars().filter(|c| *c != '\0') {
        let mut units = [0; 2];
        let units = c.encode_utf16(&mut units);
        if at + units.len() >= to.len() {
            break;
        }
        to[at..at + units.len()].copy_from_slice(units);
        at += units.len();
    }
}

fn note(window: HWND) -> NOTIFYICONDATAW {
    NOTIFYICONDATAW {
        cbSize: size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: window,
        uID: 1,
        uCallbackMessage: TRAY,
        hIcon: picture(),
        ..Default::default()
    }
}

/// Windows shows it in the corner. That takes an icon in the tray, if only for a while.
pub fn notify(title: &str, words: &str) {
    unsafe {
        let worker = HWND(WORKER.load(Ordering::Acquire) as *mut _);
        let has_tray = shown(|s| s.tray.is_some()) == Some(true);
        let mut n = note(if has_tray { parent().unwrap_or(worker) } else { worker });
        n.uFlags = NIF_INFO | NIF_ICON | NIF_TIP;
        put(&mut n.szInfoTitle, title);
        put(&mut n.szInfo, words);
        put(&mut n.szTip, title);
        // An icon from the last note may still be there.
        if has_tray || !Shell_NotifyIconW(NIM_ADD, &n).as_bool() {
            let _ = Shell_NotifyIconW(NIM_MODIFY, &n);
        }
        if !has_tray {
            static LAST: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
            let own = LAST.fetch_add(1, Ordering::Relaxed) + 1;
            std::thread::spawn(move || {
                std::thread::sleep(std::time::Duration::from_secs(10));
                if LAST.load(Ordering::Relaxed) == own {
                    post(Box::new(|| {
                        let worker = HWND(WORKER.load(Ordering::Acquire) as *mut _);
                        let _ = Shell_NotifyIconW(NIM_DELETE, &note(worker));
                    }));
                }
            });
        }
    }
}

const WIDE_TEXT: u32 = 13;

/// Another program can have the clipboard for a moment.
unsafe fn with_clipboard<T>(work: impl FnOnce() -> Option<T>) -> Option<T> {
    let owner = HWND(WORKER.load(Ordering::Acquire) as *mut _);
    let mut tries = (0..10).map(|i| {
        if i > 0 {
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        OpenClipboard(Some(owner)).is_ok()
    });
    if !tries.any(|good| good) {
        return None;
    }
    let out = work();
    let _ = CloseClipboard();
    out
}

pub fn copy(words: &str) {
    let units: Vec<u16> = words.encode_utf16().chain([0]).collect();
    unsafe {
        with_clipboard(|| {
            EmptyClipboard().ok()?;
            let memory = GlobalAlloc(GMEM_MOVEABLE, units.len() * 2).ok()?;
            let at = GlobalLock(memory).cast::<u16>();
            if at.is_null() {
                let _ = GlobalFree(Some(memory));
                return None;
            }
            at.copy_from_nonoverlapping(units.as_ptr(), units.len());
            let _ = GlobalUnlock(memory);
            // From now on it belongs to Windows.
            SetClipboardData(WIDE_TEXT, Some(HANDLE(memory.0))).ok()
        });
    }
}

pub fn paste() -> Option<String> {
    unsafe {
        with_clipboard(|| {
            let memory = HGLOBAL(GetClipboardData(WIDE_TEXT).ok()?.0);
            let at = GlobalLock(memory).cast::<u16>();
            if at.is_null() {
                return None;
            }
            let units = std::slice::from_raw_parts(at, GlobalSize(memory) / 2);
            let end = units.iter().position(|u| *u == 0).unwrap_or(units.len());
            let text = String::from_utf16_lossy(&units[..end]);
            let _ = GlobalUnlock(memory);
            Some(text)
        })
    }
}

// ---- the icon of an app ----

/// Puts a picture into a program, so that Windows shows it for the file. `near` is where the app
/// will be, because Windows can only do this to a file.
pub fn with_icon(program: &[u8], near: &Path, png: &[u8]) -> Result<Vec<u8>, String> {
    let size = |at: usize| png.get(at..at + 4).map_or(0, |b| u32::from_be_bytes(b.try_into().expect("4 bytes")));
    let (width, height) = (size(16), size(20));
    if width != height || !(16..=256).contains(&width) {
        return Err(format!("the icon is {width} by {height} points; make it 256 by 256"));
    }
    let file = near.with_extension("icon-part");
    let fail = |e: String| format!("can't put the icon into the app: {e}");
    std::fs::write(&file, program).map_err(|e| fail(e.to_string()))?;
    let done = unsafe { put_icon(&file, png, width) }.map_err(|e| fail(e.to_string()));
    let out = done.and_then(|_| std::fs::read(&file).map_err(|e| fail(e.to_string())));
    let _ = std::fs::remove_file(&file);
    out
}

unsafe fn put_icon(file: &Path, png: &[u8], width: u32) -> windows::core::Result<()> {
    const ICON: PCWSTR = PCWSTR(3 as *const u16);
    const GROUP: PCWSTR = PCWSTR(14 as *const u16);
    const ONE: PCWSTR = PCWSTR(1 as *const u16);
    // The icon of Fire has this language and number too, see `build.rs`, and this takes its place.
    const ENGLISH: u16 = 0x409;
    // One picture, whose size is 0 when it is 256.
    let mut group: Vec<u8> = vec![0, 0, 1, 0, 1, 0, width as u8, width as u8, 0, 0, 1, 0, 32, 0];
    group.extend((png.len() as u32).to_le_bytes());
    group.extend(1u16.to_le_bytes());
    let update = BeginUpdateResourceW(&HSTRING::from(file.as_os_str()), false)?;
    let add = |kind, data: &[u8]| UpdateResourceW(update, kind, ONE, ENGLISH, Some(data.as_ptr().cast()), data.len() as u32);
    let good = add(ICON, png).and_then(|_| add(GROUP, &group));
    EndUpdateResourceW(update, good.is_err())?;
    good
}
