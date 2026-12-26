mod clipboard;
mod patch;

use patch::Patch;
use sidestage_core::state::{State, window};
use sidestage_core::{inject, input, screen};
use std::cell::RefCell;
use std::ffi::c_void;
use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
use std::sync::mpsc::{Sender, channel};
use std::sync::{Mutex, OnceLock};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::System::LibraryLoader::{DisableThreadLibraryCalls, GetModuleFileNameW, GetModuleHandleW, GetProcAddress};
use windows::Win32::System::StationsAndDesktops::{GetThreadDesktop, GetUserObjectInformationW, UOI_NAME};
use windows::Win32::System::Threading::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Shell::{NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY, NIM_SETVERSION, NOTIFY_ICON_MESSAGE, NOTIFYICONDATAW, Shell_NotifyIconGetRect};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{BOOL, PCSTR, PCWSTR, w};

static STATE: OnceLock<State> = OnceLock::new();
static PATH: OnceLock<String> = OnceLock::new();
static QUEUE: OnceLock<Mutex<Sender<Work>>> = OnceLock::new();

enum Work {
    Play(Vec<INPUT>, Option<Sender<()>>),
    Front(isize),
}

unsafe impl Send for Work {}

pub(crate) fn state() -> &'static State {
    STATE.get().expect("the shim is loaded")
}

fn work(item: Work) {
    let queue = QUEUE.get_or_init(|| {
        let (sender, receiver) = channel();
        std::thread::spawn(move || {
            for item in receiver {
                match item {
                    Work::Play(events, done) => {
                        input::play(state(), &events);
                        if let Some(done) = done {
                            let _ = done.send(());
                        }
                    }
                    Work::Front(target) => input::activate(state(), HWND(target as *mut c_void)),
                }
                PENDING.fetch_sub(1, SeqCst);
            }
        });
        Mutex::new(sender)
    });
    PENDING.fetch_add(1, SeqCst);
    if !queue.lock().is_ok_and(|queue| queue.send(item).is_ok()) {
        PENDING.fetch_sub(1, SeqCst);
        state().shared.lost_input.fetch_add(1, SeqCst);
    }
}

unsafe extern "system" fn any_window(_: HWND, found: LPARAM) -> BOOL {
    unsafe { *(found.0 as *mut bool) = true };
    false.into()
}

fn play(events: Vec<INPUT>) {
    let mut busy = CALLBACKS.with_borrow(|all| !all.is_empty());
    let _ = unsafe { EnumThreadWindows(GetCurrentThreadId(), Some(any_window), LPARAM(&mut busy as *mut bool as isize)) };
    if busy {
        return work(Work::Play(events, None));
    }
    let (sender, receiver) = channel();
    work(Work::Play(events, Some(sender)));
    let _ = receiver.recv_timeout(std::time::Duration::from_secs(3));
}

pub(crate) fn fail(error: WIN32_ERROR) -> BOOL {
    unsafe { SetLastError(error) };
    false.into()
}

macro_rules! original {
    ($slot:ident, $kind:ty) => {
        std::mem::transmute::<usize, $kind>($slot.load(SeqCst))
    };
}

static PENDING: AtomicUsize = AtomicUsize::new(0);
static KEY_STATE: AtomicUsize = AtomicUsize::new(0);
static LOAD: AtomicUsize = AtomicUsize::new(0);
static EXIT: AtomicUsize = AtomicUsize::new(0);
static LOOSE: OnceLock<bool> = OnceLock::new();
static THREAD_INFO: AtomicUsize = AtomicUsize::new(0);
static SET_HOOK_W: AtomicUsize = AtomicUsize::new(0);
static SET_HOOK_A: AtomicUsize = AtomicUsize::new(0);
static UNHOOK: AtomicUsize = AtomicUsize::new(0);
static CREATE: AtomicUsize = AtomicUsize::new(0);
static COPY: AtomicUsize = AtomicUsize::new(0);
static STRETCH: AtomicUsize = AtomicUsize::new(0);

unsafe extern "system" fn send_input(count: u32, events: *const INPUT, size: i32) -> u32 {
    if events.is_null() || size != size_of::<INPUT>() as i32 {
        let _ = fail(ERROR_INVALID_PARAMETER);
        return 0;
    }
    play(unsafe { std::slice::from_raw_parts(events, count as usize) }.to_vec());
    count
}

unsafe extern "system" fn keybd_event(key: u8, scan: u8, flags: u32, extra: usize) {
    let ki = KEYBDINPUT { wVk: VIRTUAL_KEY(key as u16), wScan: scan as u16, dwFlags: KEYBD_EVENT_FLAGS(flags), time: 0, dwExtraInfo: extra };
    play(vec![INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki } }]);
}

unsafe extern "system" fn mouse_event(flags: u32, dx: i32, dy: i32, data: u32, extra: usize) {
    let mi = MOUSEINPUT { dx, dy, mouseData: data, dwFlags: MOUSE_EVENT_FLAGS(flags), time: 0, dwExtraInfo: extra };
    play(vec![INPUT { r#type: INPUT_MOUSE, Anonymous: INPUT_0 { mi } }]);
}

unsafe extern "system" fn foreground() -> HWND {
    state().front()
}

unsafe extern "system" fn set_foreground(target: HWND) -> BOOL {
    if !unsafe { IsWindow(Some(target)) }.as_bool() {
        return fail(ERROR_INVALID_WINDOW_HANDLE);
    }
    if unsafe { GetWindowThreadProcessId(target, None) == GetCurrentThreadId() } {
        input::activate(state(), target);
    } else {
        state().set_front(target);
        work(Work::Front(target.0 as isize));
    }
    true.into()
}

unsafe extern "system" fn thread_info(thread: u32, info: *mut GUITHREADINFO) -> BOOL {
    let thread = if thread == 0 { unsafe { GetWindowThreadProcessId(state().front(), None) } } else { thread };
    unsafe { original!(THREAD_INFO, unsafe extern "system" fn(u32, *mut GUITHREADINFO) -> BOOL)(thread, info) }
}

unsafe extern "system" fn cursor(point: *mut POINT) -> BOOL {
    if point.is_null() {
        return fail(ERROR_INVALID_PARAMETER);
    }
    unsafe { *point = state().cursor() };
    true.into()
}

unsafe extern "system" fn set_cursor(x: i32, y: i32) -> BOOL {
    state().set_cursor(POINT { x, y });
    true.into()
}

unsafe extern "system" fn key_state(key: i32) -> i16 {
    if state().down(key as usize) { i16::MIN } else { 0 }
}

unsafe extern "system" fn button_state(key: i32) -> i16 {
    if matches!(key, 1 | 2 | 4 | 5 | 6) {
        return unsafe { key_state(key) };
    }
    unsafe { original!(KEY_STATE, unsafe extern "system" fn(i32) -> i16)(key) }
}

unsafe extern "system" fn register(target: HWND, id: i32, modifiers: u32, key: u32) -> BOOL {
    if state().add_hotkey(unsafe { GetCurrentThreadId() }, target, id, modifiers, key) { true.into() } else { fail(ERROR_HOTKEY_ALREADY_REGISTERED) }
}

unsafe extern "system" fn unregister(target: HWND, id: i32) -> BOOL {
    if state().remove_hotkey(unsafe { GetCurrentThreadId() }, target, id) { true.into() } else { fail(ERROR_HOTKEY_NOT_REGISTERED) }
}

unsafe extern "system" fn refuse_switch(_: *mut c_void) -> BOOL {
    state().shared.refused_switches.fetch_add(1, SeqCst);
    fail(ERROR_ACCESS_DENIED)
}

unsafe extern "system" fn tray(action: u32, data: *const NOTIFYICONDATAW) -> BOOL {
    if data.is_null() {
        return fail(ERROR_INVALID_PARAMETER);
    }
    let mut copy = NOTIFYICONDATAW::default();
    unsafe {
        let size = ((*(data as *const u32)) as usize).min(size_of::<NOTIFYICONDATAW>());
        std::ptr::copy_nonoverlapping(data as *const u8, &mut copy as *mut _ as *mut u8, size);
    }
    let data = &copy;
    let Some(_held) = state().locked() else { return fail(ERROR_BUSY) };
    let icons = &state().shared.tray;
    let known = icons.iter().find(|icon| icon.window.load(SeqCst) == data.hWnd.0 as i64 && icon.id.load(SeqCst) == data.uID);
    let action = NOTIFY_ICON_MESSAGE(action);
    let icon = match action {
        NIM_ADD if known.is_some() => return fail(ERROR_ALREADY_EXISTS),
        NIM_ADD => icons.iter().find(|icon| {
            let owner = icon.window.load(SeqCst);
            owner == 0 || !unsafe { IsWindow(Some(window(owner))) }.as_bool()
        }),
        _ => known,
    };
    let Some(icon) = icon else { return fail(ERROR_NOT_FOUND) };
    match action {
        NIM_DELETE => icon.window.store(0, SeqCst),
        NIM_SETVERSION => icon.version.store(unsafe { data.Anonymous.uVersion }, SeqCst),
        NIM_ADD | NIM_MODIFY => {
            if action == NIM_ADD {
                icon.version.store(0, SeqCst);
                icon.message.store(0, SeqCst);
                icon.tip.iter().for_each(|unit| unit.store(0, SeqCst));
                icon.id.store(data.uID, SeqCst);
            }
            if data.uFlags.contains(NIF_MESSAGE) {
                icon.message.store(data.uCallbackMessage, SeqCst);
            }
            if data.uFlags.contains(NIF_TIP) {
                let tip = data.szTip;
                icon.tip.iter().take(63).zip(tip).for_each(|(slot, unit)| slot.store(unit as u32, SeqCst));
            }
            icon.window.store(data.hWnd.0 as i64, SeqCst);
        }
        _ => {}
    }
    true.into()
}

unsafe extern "system" fn tray_narrow(action: u32, data: *const NOTIFYICONDATAW) -> BOOL {
    if data.is_null() {
        return fail(ERROR_INVALID_PARAMETER);
    }
    let mut wide = NOTIFYICONDATAW::default();
    unsafe {
        let head = std::mem::offset_of!(NOTIFYICONDATAW, szTip);
        std::ptr::copy_nonoverlapping(data as *const u8, &mut wide as *mut _ as *mut u8, head);
        if NOTIFY_ICON_MESSAGE(action) == NIM_SETVERSION {
            let size = (*(data as *const u32)) as usize;
            let at = head + 128 + 4 + 4 + 256;
            wide.Anonymous.uVersion = if size >= at + 4 { (data as *const u8).add(at).cast::<u32>().read_unaligned() } else { 0 };
        }
        wide.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
        for index in 0..63 {
            let byte = *(data as *const u8).add(head + index);
            if byte == 0 {
                break;
            }
            let tip = &raw mut wide.szTip as *mut u16;
            tip.add(index).write_unaligned(byte as u16);
        }
        tray(action, &wide)
    }
}

thread_local! {
    static CALLBACKS: RefCell<Vec<(isize, HOOKPROC)>> = const { RefCell::new(Vec::new()) };
}

unsafe extern "system" fn hook_window(own: HWND, message: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    if message == WM_COPYDATA {
        let copy = unsafe { &*(l.0 as *const COPYDATASTRUCT) };
        let callback = CALLBACKS.with_borrow(|all| all.iter().find(|(window, _)| *window == own.0 as isize).and_then(|(_, callback)| *callback));
        if let (true, Some(callback)) = (copy.dwData == input::HOOK_MARK, callback) {
            let answer = unsafe { callback(HC_ACTION as i32, w, LPARAM(copy.lpData as isize)) };
            return LRESULT(if answer.0 != 0 { input::SWALLOW as isize } else { 0 });
        }
    }
    if message == WM_NCDESTROY {
        let _ = CALLBACKS.try_with(|all| all.borrow_mut().retain(|(window, _)| *window != own.0 as isize));
    }
    unsafe { DefWindowProcW(own, message, w, l) }
}

fn add_hook(kind: i32, callback: HOOKPROC) -> HHOOK {
    unsafe {
        static CLASS: OnceLock<u16> = OnceLock::new();
        CLASS.get_or_init(|| RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(hook_window), lpszClassName: w!("SidestageHook"), ..Default::default() }));
        let Ok(own) = CreateWindowExW(WINDOW_EX_STYLE(0), w!("SidestageHook"), PCWSTR::null(), WINDOW_STYLE(0), 0, 0, 0, 0, Some(HWND_MESSAGE), None, None, None) else { return HHOOK::default() };
        let Some(_held) = state().locked() else {
            let _ = DestroyWindow(own);
            return HHOOK::default();
        };
        let Some(free) = state().shared.hooks.iter().find(|hook| {
            let known = hook.window.load(SeqCst);
            known == 0 || !IsWindow(Some(window(known))).as_bool()
        }) else {
            let _ = DestroyWindow(own);
            let _ = fail(ERROR_NOT_ENOUGH_MEMORY);
            return HHOOK::default();
        };
        CALLBACKS.with_borrow_mut(|all| all.push((own.0 as isize, callback)));
        free.kind.store(kind as u32, SeqCst);
        free.window.store(own.0 as i64, SeqCst);
        HHOOK(own.0)
    }
}

type SetHook = unsafe extern "system" fn(i32, HOOKPROC, HINSTANCE, u32) -> HHOOK;

unsafe extern "system" fn set_hook_w(kind: i32, callback: HOOKPROC, module: HINSTANCE, thread: u32) -> HHOOK {
    if matches!(WINDOWS_HOOK_ID(kind), WH_KEYBOARD_LL | WH_MOUSE_LL) { add_hook(kind, callback) } else { unsafe { original!(SET_HOOK_W, SetHook)(kind, callback, module, thread) } }
}

unsafe extern "system" fn set_hook_a(kind: i32, callback: HOOKPROC, module: HINSTANCE, thread: u32) -> HHOOK {
    if matches!(WINDOWS_HOOK_ID(kind), WH_KEYBOARD_LL | WH_MOUSE_LL) { add_hook(kind, callback) } else { unsafe { original!(SET_HOOK_A, SetHook)(kind, callback, module, thread) } }
}

unsafe extern "system" fn unhook(hook: HHOOK) -> BOOL {
    let ours = !hook.is_invalid() && state().locked().is_some_and(|_held| state().shared.hooks.iter().any(|entry| entry.window.compare_exchange(hook.0 as i64, 0, SeqCst, SeqCst).is_ok()));
    if ours {
        let _ = unsafe { PostMessageW(Some(window(hook.0 as i64)), WM_CLOSE, WPARAM(0), LPARAM(0)) };
        return true.into();
    }
    unsafe { original!(UNHOOK, unsafe extern "system" fn(HHOOK) -> BOOL)(hook) }
}

type Copy = unsafe extern "system" fn(HDC, i32, i32, i32, i32, HDC, i32, i32, u32) -> BOOL;
type Stretch = unsafe extern "system" fn(HDC, i32, i32, i32, i32, HDC, i32, i32, i32, i32, u32) -> BOOL;

unsafe fn from_screen(source: HDC, area: RECT, then: impl FnOnce(HDC) -> BOOL) -> Option<BOOL> {
    let (width, height) = (area.right - area.left, area.bottom - area.top);
    let whole = !source.is_invalid() && unsafe { GetObjectType(HGDIOBJ(source.0)) == OBJ_DC.0 as u32 && WindowFromDC(source) == GetDesktopWindow() };
    if !whole || width <= 0 || height <= 0 {
        return None;
    }
    unsafe {
        let canvas = CreateCompatibleDC(Some(source));
        let sheet = CreateCompatibleBitmap(source, width, height);
        let old = SelectObject(canvas, sheet.into());
        let list: Vec<HWND> = screen::all().into_iter().filter(|&window| screen::drawable(window)).collect();
        screen::draw(canvas, source, &list, POINT { x: area.left, y: area.top }, width, height);
        let done = then(canvas);
        SelectObject(canvas, old);
        let _ = DeleteObject(sheet.into());
        let _ = DeleteDC(canvas);
        Some(done)
    }
}

#[allow(clippy::too_many_arguments)]
unsafe extern "system" fn copy(target: HDC, x: i32, y: i32, width: i32, height: i32, source: HDC, left: i32, top: i32, how: u32) -> BOOL {
    unsafe {
        let real = original!(COPY, Copy);
        let area = RECT { left, top, right: left.saturating_add(width), bottom: top.saturating_add(height) };
        from_screen(source, area, |canvas| real(target, x, y, width, height, canvas, 0, 0, how & !CAPTUREBLT.0)).unwrap_or_else(|| real(target, x, y, width, height, source, left, top, how))
    }
}

#[allow(clippy::too_many_arguments)]
unsafe extern "system" fn stretch(target: HDC, x: i32, y: i32, width: i32, height: i32, source: HDC, left: i32, top: i32, wide: i32, high: i32, how: u32) -> BOOL {
    unsafe {
        let real = original!(STRETCH, Stretch);
        let area = RECT { left, top, right: left.saturating_add(wide), bottom: top.saturating_add(high) };
        from_screen(source, area, |canvas| real(target, x, y, width, height, canvas, 0, 0, wide, high, how & !CAPTUREBLT.0)).unwrap_or_else(|| real(target, x, y, width, height, source, left, top, wide, high, how))
    }
}

#[derive(PartialEq)]
enum Place {
    Here,
    Sandbox,
    Forbidden,
}

unsafe fn destination(line: *const u16, info: *const STARTUPINFOW) -> Place {
    let wanted = unsafe { if info.is_null() || (*info).lpDesktop.is_null() { String::new() } else { (*info).lpDesktop.to_string().unwrap_or_default() } };
    let last = wanted.rsplit('\\').next().unwrap_or_default().to_lowercase();
    let here = last.is_empty() || desktop().is_some_and(|own| own.to_lowercase() == last);
    let helper = !line.is_null() && unsafe { PCWSTR(line).to_string() }.is_ok_and(|line| line.contains("--type="));
    match (here, helper) {
        (true, false) => Place::Here,
        (true, true) => Place::Sandbox,
        (false, true) if last.starts_with("sbox_") => Place::Sandbox,
        _ => Place::Forbidden,
    }
}

fn image(process: HANDLE) -> Option<String> {
    let (mut path, mut length) = ([0u16; 1024], 1024);
    unsafe { QueryFullProcessImageNameW(process, PROCESS_NAME_WIN32, windows::core::PWSTR(path.as_mut_ptr()), &mut length) }.ok()?;
    Some(String::from_utf16_lossy(&path[..length as usize]).to_lowercase())
}

unsafe extern "system" fn load(file: PCWSTR, reserved: HANDLE, flags: u32) -> HMODULE {
    let wanted = if file.is_null() { String::new() } else { unsafe { file.to_string() }.unwrap_or_default().to_lowercase() };
    let is_wpf = || [w!("wpfgfx_v0400.dll"), w!("wpfgfx_cor3.dll")].into_iter().any(|name| unsafe { GetModuleHandleW(name) }.is_ok());
    if (wanted.ends_with("d3d9.dll") || wanted.ends_with("d3d9")) && is_wpf() {
        let _ = fail(ERROR_MOD_NOT_FOUND);
        return HMODULE::default();
    }
    unsafe { original!(LOAD, unsafe extern "system" fn(PCWSTR, HANDLE, u32) -> HMODULE)(file, reserved, flags) }
}

unsafe extern "system" fn leave(code: u32) {
    let until = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while PENDING.load(SeqCst) > 0 && std::time::Instant::now() < until {
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    unsafe { original!(EXIT, unsafe extern "system" fn(u32))(code) }
}

type Create = unsafe extern "system" fn(HANDLE, PCWSTR, *mut u16, *const c_void, *const c_void, BOOL, u32, *const c_void, PCWSTR, *const STARTUPINFOW, *mut PROCESS_INFORMATION, *mut HANDLE) -> BOOL;

#[allow(clippy::too_many_arguments)]
unsafe extern "system" fn create(token: HANDLE, app: PCWSTR, line: *mut u16, process: *const c_void, thread: *const c_void, inherit: BOOL, flags: u32, env: *const c_void, folder: PCWSTR, info: *const STARTUPINFOW, out: *mut PROCESS_INFORMATION, new: *mut HANDLE) -> BOOL {
    unsafe {
        let place = destination(line, info);
        if place == Place::Forbidden {
            state().shared.refused_children.fetch_add(1, SeqCst);
            return fail(ERROR_ACCESS_DENIED);
        }
        let made = original!(CREATE, Create)(token, app, line, process, thread, inherit, flags | CREATE_SUSPENDED.0, env, folder, info, out, new);
        if !made.as_bool() {
            return made;
        }
        let child = &*out;
        let twin = place == Place::Sandbox && image(child.hProcess).is_some_and(|path| image(GetCurrentProcess()) == Some(path));
        if twin {
            state().shared.skipped.fetch_add(1, SeqCst);
        } else if !(inject::fits(child.hProcess) && PATH.get().is_some_and(|path| inject::load(child.hProcess, path).is_ok())) {
            if !LOOSE.get().is_some_and(|loose| *loose) {
                state().shared.refused_children.fetch_add(1, SeqCst);
                let _ = TerminateProcess(child.hProcess, 1);
                let _ = CloseHandle(child.hThread);
                let _ = CloseHandle(child.hProcess);
                *out = PROCESS_INFORMATION::default();
                return fail(ERROR_ACCESS_DENIED);
            }
            state().shared.skipped.fetch_add(1, SeqCst);
        }
        if flags & CREATE_SUSPENDED.0 == 0 {
            ResumeThread(child.hThread);
        }
        made
    }
}

fn place(module: &str, name: &str, detour: *mut c_void, original: Option<&'static AtomicUsize>) -> Option<Patch> {
    let (module, name) = (sidestage_core::wide(module), format!("{name}\0"));
    let target = unsafe { GetProcAddress(GetModuleHandleW(PCWSTR(module.as_ptr())).ok()?, PCSTR(name.as_ptr())) }? as usize;
    Some(Patch { target, detour: detour as usize, original })
}

fn desktop() -> Option<String> {
    let mut text = [0u16; 128];
    unsafe {
        let desk = GetThreadDesktop(GetCurrentThreadId()).ok()?;
        GetUserObjectInformationW(HANDLE(desk.0), UOI_NAME, Some(text.as_mut_ptr() as *mut c_void), 256, None).ok()?;
    }
    let end = text.iter().position(|&unit| unit == 0)?;
    Some(String::from_utf16_lossy(&text[..end])).filter(|name| name.starts_with("sidestage-"))
}

fn begin(module: HINSTANCE) -> bool {

    let Some(name) = desktop() else { return false };
    let Ok(opened) = State::open(&name) else { return false };
    let mut path = [0u16; 1024];
    let count = unsafe { GetModuleFileNameW(Some(module.into()), &mut path) } as usize;
    let _ = PATH.set(String::from_utf16_lossy(&path[..count]));
    let _ = STATE.set(opened);
    let _ = LOOSE.set(std::env::var_os("SIDESTAGE_LOOSE").is_some());
    std::hint::black_box(Shell_NotifyIconGetRect as unsafe fn(_) -> _);
    let user = "user32.dll";
    let patches = [
        place(user, "SendInput", send_input as *mut c_void, None),
        place(user, "keybd_event", keybd_event as *mut c_void, None),
        place(user, "mouse_event", mouse_event as *mut c_void, None),
        place(user, "GetForegroundWindow", foreground as *mut c_void, None),
        place(user, "SetForegroundWindow", set_foreground as *mut c_void, None),
        place(user, "GetGUIThreadInfo", thread_info as *mut c_void, Some(&THREAD_INFO)),
        place(user, "GetCursorPos", cursor as *mut c_void, None),
        place(user, "SetCursorPos", set_cursor as *mut c_void, None),
        place(user, "GetAsyncKeyState", key_state as *mut c_void, None),
        place(user, "GetKeyState", button_state as *mut c_void, Some(&KEY_STATE)),
        place(user, "RegisterHotKey", register as *mut c_void, None),
        place(user, "UnregisterHotKey", unregister as *mut c_void, None),
        place(user, "SwitchDesktop", refuse_switch as *mut c_void, None),
        place(user, "SetWindowsHookExW", set_hook_w as *mut c_void, Some(&SET_HOOK_W)),
        place(user, "SetWindowsHookExA", set_hook_a as *mut c_void, Some(&SET_HOOK_A)),
        place(user, "UnhookWindowsHookEx", unhook as *mut c_void, Some(&UNHOOK)),
        place("gdi32.dll", "BitBlt", copy as *mut c_void, Some(&COPY)),
        place("gdi32.dll", "StretchBlt", stretch as *mut c_void, Some(&STRETCH)),
        place("shell32.dll", "Shell_NotifyIconW", tray as *mut c_void, None),
        place("shell32.dll", "Shell_NotifyIconA", tray_narrow as *mut c_void, None),
        place("kernelbase.dll", "LoadLibraryExW", load as *mut c_void, Some(&LOAD)),
        place("ntdll.dll", "RtlExitUserProcess", leave as *mut c_void, Some(&EXIT)),
        place("kernelbase.dll", "CreateProcessInternalW", create as *mut c_void, Some(&CREATE)),
    ]
    .into_iter()
    .chain(clipboard::detours().into_iter().map(|(name, detour)| place(user, name, detour, None)))
    .collect::<Option<Vec<_>>>();
    if !patches.is_some_and(|patches| unsafe { patch::apply(&patches) }) {
        return false;
    }
    state().shared.shims.fetch_add(1, SeqCst);
    true
}

#[unsafe(no_mangle)]
unsafe extern "system" fn DllMain(module: HINSTANCE, reason: u32, _: *mut c_void) -> BOOL {
    if reason != 1 {
        return true.into();
    }
    let _ = unsafe { DisableThreadLibraryCalls(module.into()) };
    begin(module).into()
}
