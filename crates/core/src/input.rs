use crate::Res;
use crate::state::{State, window};
use std::ffi::c_void;
use std::sync::atomic::{AtomicI64, Ordering::SeqCst};
use std::thread::sleep;
use std::time::Duration;
use windows::Win32::Foundation::{HWND, LPARAM, POINT, WPARAM};
use windows::Win32::Graphics::Gdi::ScreenToClient;
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::System::Threading::{AttachThreadInput, GetCurrentThreadId};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

pub const SWALLOW: usize = 0x5a5a;
pub const HOOK_MARK: usize = 0x41_44_48;
static WAITING: AtomicI64 = AtomicI64::new(0);
static LAST: AtomicI64 = AtomicI64::new(0);
static UNICODE: AtomicI64 = AtomicI64::new(0);

fn pack(x: i32, y: i32) -> LPARAM {
    LPARAM(((y as u16 as u32) << 16 | x as u16 as u32) as i32 as isize)
}

fn post(window: HWND, message: u32, w: usize, l: LPARAM) -> Res<()> {
    unsafe { PostMessageW(Some(window), message, WPARAM(w), l) }.map_err(|error| format!("the window did not take input: {error}"))
}

pub fn send(window: HWND, message: u32, w: usize, l: LPARAM) -> Option<usize> {
    let mut result = 0usize;
    let ok = unsafe { SendMessageTimeoutW(window, message, WPARAM(w), l, SMTO_ABORTIFHUNG, 1000, Some(&mut result)) };
    (ok.0 != 0).then_some(result)
}

fn settle(window: HWND, posted: usize) {
    for _ in 0..posted * 3 + 3 {
        if send(window, WM_NULL, 0, LPARAM(0)).is_none() {
            return;
        }
    }
}

fn attached<T>(window: HWND, act: impl FnOnce() -> T) -> Res<T> {
    unsafe {
        let (own, other) = (GetCurrentThreadId(), GetWindowThreadProcessId(window, None));
        if own == other {
            return Ok(act());
        }
        if !AttachThreadInput(own, other, true).as_bool() {
            return Err("the app's input queue is not reachable".into());
        }
        let result = act();
        let _ = AttachThreadInput(own, other, false);
        Ok(result)
    }
}

pub fn root(window: HWND) -> HWND {
    unsafe { GetAncestor(window, GA_ROOT) }
}

pub fn at(point: POINT) -> Res<HWND> {
    let window = unsafe { WindowFromPoint(point) };
    if window.is_invalid() { Err(format!("no window at {},{}", point.x, point.y)) } else { Ok(window) }
}

fn reach(state: &State, point: POINT) -> Res<HWND> {
    state.set_cursor(point);
    for _ in 0..30 {
        if at(point).is_ok() {
            break;
        }
        let _ = mouse(state, WM_MOUSEMOVE, 0, 0);
        sleep(Duration::from_millis(20));
    }
    at(point)
}

pub fn tray(state: &State, index: usize, button: &str) -> Res<()> {
    let icon = state.shared.tray.get(index).filter(|icon| icon.window.load(SeqCst) != 0).ok_or("there is no such tray icon")?;
    let (target, id, message) = (window(icon.window.load(SeqCst)), icon.id.load(SeqCst), icon.message.load(SeqCst));
    let modern = icon.version.load(SeqCst) >= 4;
    let point = state.cursor();
    let tell = |event: u32| if modern { post(target, message, pack(point.x, point.y).0 as usize & 0xffff_ffff, LPARAM((event | (id & 0xffff) << 16) as isize)) } else { post(target, message, id as usize, LPARAM(event as isize)) };
    state.set_front(target);
    match button {
        "right" => {
            tell(WM_RBUTTONDOWN)?;
            tell(WM_RBUTTONUP)?;
            if modern { tell(WM_CONTEXTMENU) } else { Ok(()) }
        }
        "double" => [WM_LBUTTONDOWN, WM_LBUTTONUP, WM_LBUTTONDBLCLK, WM_LBUTTONUP].into_iter().try_for_each(tell),
        _ => {
            tell(WM_LBUTTONDOWN)?;
            tell(WM_LBUTTONUP)?;
            if modern { tell(WM_USER) } else { Ok(()) }
        }
    }
}

pub fn class(window: HWND) -> String {
    let mut text = [0u16; 256];
    let count = unsafe { GetClassNameW(window, &mut text) };
    String::from_utf16_lossy(&text[..count.max(0) as usize])
}

fn is_menu(window: HWND) -> bool {
    class(window) == "#32768"
}

pub fn above_others(top: HWND) -> bool {
    settle(top, 1);
    let mut next = unsafe { GetTopWindow(None) }.unwrap_or_default();
    while !next.is_invalid() && next != top {
        let style = unsafe { GetWindowLongPtrW(next, GWL_EXSTYLE) } as u32;
        let owner = unsafe { GetWindow(next, GW_OWNER) }.unwrap_or_default();
        if unsafe { IsWindowVisible(next).as_bool() && !IsIconic(next).as_bool() } && style & (WS_EX_TOPMOST.0 | WS_EX_NOACTIVATE.0 | WS_EX_TOOLWINDOW.0) == 0 && owner != top {
            return false;
        }
        next = unsafe { GetWindow(next, GW_HWNDNEXT) }.unwrap_or_default();
    }
    next == top
}

pub fn activate(state: &State, window: HWND) {
    let top = root(window);
    unsafe {
        if GetWindowLongPtrW(top, GWL_EXSTYLE) as u32 & WS_EX_NOACTIVATE.0 != 0 || is_menu(top) {
            return;
        }
        if IsIconic(top).as_bool() {
            let _ = ShowWindowAsync(top, SW_RESTORE);
            settle(top, 1);
        }
        let stay = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS;
        let _ = SetWindowPos(top, Some(HWND_TOP), 0, 0, 0, 0, stay);
        if GetWindowLongPtrW(top, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST.0 == 0 && !above_others(top) {
            let _ = SetWindowPos(top, Some(HWND_TOPMOST), 0, 0, 0, 0, stay);
            let _ = SetWindowPos(top, Some(HWND_NOTOPMOST), 0, 0, 0, 0, stay);
        }
        let _ = attached(top, || {
            if GetActiveWindow() != top {
                let _ = SetActiveWindow(top);
            }
        });
    }
    state.set_front(top);
}

pub fn focus(window: HWND) -> HWND {
    let mut info = GUITHREADINFO { cbSize: size_of::<GUITHREADINFO>() as u32, ..Default::default() };
    let _ = unsafe { GetGUIThreadInfo(GetWindowThreadProcessId(window, None), &mut info) };
    [info.hwndMenuOwner, info.hwndFocus, info.hwndActive].into_iter().find(|window| !window.is_invalid()).unwrap_or(window)
}

fn hooked<T>(state: &State, kind: WINDOWS_HOOK_ID, message: u32, data: &T) -> bool {
    let copy = COPYDATASTRUCT { dwData: HOOK_MARK, cbData: size_of::<T>() as u32, lpData: data as *const T as *mut c_void };
    let targets: Vec<i64> = match state.locked() {
        Some(_held) => state.shared.hooks.iter().rev().filter(|hook| hook.kind.load(SeqCst) == kind.0 as u32).map(|hook| hook.window.load(SeqCst)).filter(|&target| target != 0).collect(),
        None => return false,
    };
    for target in targets {
        if !unsafe { IsWindow(Some(window(target))) }.as_bool() {
            for hook in &state.shared.hooks {
                let _ = hook.window.compare_exchange(target, 0, SeqCst, SeqCst);
            }
            continue;
        }
        if send(window(target), WM_COPYDATA, message as usize, LPARAM(&copy as *const _ as isize)) == Some(SWALLOW) {
            return true;
        }
    }
    false
}

fn sides(key: u16) -> &'static [u16] {
    match key {
        0x10 | 0xa0 => &[0x10, 0xa0],
        0xa1 => &[0x10, 0xa1],
        0x11 | 0xa2 => &[0x11, 0xa2],
        0xa3 => &[0x11, 0xa3],
        0x12 | 0xa4 => &[0x12, 0xa4],
        0xa5 => &[0x12, 0xa5],
        _ => &[],
    }
}

fn modifiers(state: &State) -> u32 {
    let held = |key: VIRTUAL_KEY, bit: u32| if state.down(key.0 as usize) { bit } else { 0 };
    held(VK_MENU, 1) | held(VK_CONTROL, 2) | held(VK_SHIFT, 4) | held(VK_LWIN, 8) | held(VK_RWIN, 8)
}

fn hotkey(state: &State, key: u16) -> bool {
    let held = modifiers(state);
    let found = state.locked().and_then(|_held| {
        let matching = |entry: &&crate::state::Hotkey| entry.thread.load(SeqCst) != 0 && entry.key.load(SeqCst) == key as u32 && entry.modifiers.load(SeqCst) == held;
        let entry = state.shared.hotkeys.iter().find(matching)?;
        Some((entry.thread.load(SeqCst), entry.window.load(SeqCst), entry.id.load(SeqCst)))
    });
    let Some((thread, target, id)) = found else { return false };
    let (number, detail) = (WPARAM(id as usize), LPARAM((held | (key as u32) << 16) as isize));
    let told = unsafe {
        if target == 0 { PostThreadMessageW(thread, WM_HOTKEY, number, detail) } else { PostMessageW(Some(window(target)), WM_HOTKEY, number, detail) }
    };
    if told.is_err() {
        state.remove_hotkey(thread, window(target), id);
    }
    told.is_ok()
}

pub fn key(state: &State, key: u16, scan: u16, up: bool, extended: bool, extra: usize) -> Res<()> {
    let alt = state.down(0x12) && !state.down(0x11);
    let system = alt || key == 0x12 || sides(key).contains(&0x12);
    let message = match (system, up) {
        (false, false) => WM_KEYDOWN,
        (false, true) => WM_KEYUP,
        (true, false) => WM_SYSKEYDOWN,
        (true, true) => WM_SYSKEYUP,
    };
    let scan = if scan != 0 { scan as u32 } else { unsafe { MapVirtualKeyW(key as u32, MAPVK_VK_TO_VSC) } };
    let flags = LLKHF_INJECTED.0 | (extended as u32) | (alt as u32) << 5 | (up as u32) << 7;
    let event = KBDLLHOOKSTRUCT { vkCode: key as u32, scanCode: scan, flags: KBDLLHOOKSTRUCT_FLAGS(flags), time: unsafe { windows::Win32::System::SystemInformation::GetTickCount() }, dwExtraInfo: extra };
    let swallowed = hooked(state, WH_KEYBOARD_LL, message, &event);
    for &one in sides(key).iter().chain([&key]) {
        state.shared.keys[one as usize & 0xff].store(if up || swallowed { 0 } else { 0x80 }, SeqCst);
    }
    if swallowed || (!up && hotkey(state, key)) {
        return Ok(());
    }
    let front = state.front();
    if front.is_invalid() {
        return Err("no window is in front".into());
    }
    let target = focus(front);
    let plain = sides(key).first().copied().unwrap_or(key);
    let menu_key = plain == 0x12;
    let used = if menu_key { state.shared.alt_used.swap(0, SeqCst) != 0 } else { false };
    if alt && !menu_key {
        state.shared.alt_used.store(1, SeqCst);
    }
    let message = if menu_key && up && used { WM_KEYUP } else { message };
    let shape = 1 | (scan & 0xff) << 16 | (extended as u32) << 24 | ((if menu_key { !up } else { alt }) as u32) << 29 | if up { 3 << 30 } else { 0 };
    let ready = |target: HWND| settle(target, if LAST.swap(target.0 as i64, SeqCst) == target.0 as i64 { WAITING.swap(0, SeqCst) as usize } else { 0 });
    if UNICODE.swap(0, SeqCst) != 0 || modifiers(state) != 0 {
        ready(target);
    }
    attached(target, || -> Res<()> {
        let mut keys = [0u8; 256];
        for (slot, held) in keys.iter_mut().zip(&state.shared.keys) {
            *slot = held.load(SeqCst);
        }
        let held = modifiers(state) != 0;
        let _ = unsafe { SetKeyboardState(&keys) };
        post(target, message, plain as usize, LPARAM(shape as i32 as isize))?;
        if held && !up && sides(key).is_empty() {
            sleep(Duration::from_millis(8));
        }
        settle(target, 4);
        if held {
            let _ = unsafe { SetKeyboardState(&[0u8; 256]) };
        }
        Ok(())
    })?
}

pub fn letter(state: &State, unit: u16, up: bool, extra: usize) -> Res<()> {
    if matches!(unit, 9 | 10 | 13) {
        return key(state, if unit == 9 { 9 } else { 13 }, 0, up, false, extra);
    }
    let message = if up { WM_KEYUP } else { WM_KEYDOWN };
    let flags = LLKHF_INJECTED.0 | (up as u32) << 7;
    let event = KBDLLHOOKSTRUCT { vkCode: VK_PACKET.0 as u32, scanCode: unit as u32, flags: KBDLLHOOKSTRUCT_FLAGS(flags), time: unsafe { windows::Win32::System::SystemInformation::GetTickCount() }, dwExtraInfo: extra };
    if hooked(state, WH_KEYBOARD_LL, message, &event) || up {
        return Ok(());
    }
    let front = state.front();
    if front.is_invalid() {
        return Err("no window is in front".into());
    }
    let target = focus(front);
    if LAST.swap(target.0 as i64, SeqCst) != target.0 as i64 {
        WAITING.store(0, SeqCst);
    }
    UNICODE.store(1, SeqCst);
    post(target, WM_CHAR, unit as usize, LPARAM(1))?;
    if WAITING.fetch_add(1, SeqCst) >= 63 {
        settle(target, WAITING.swap(0, SeqCst) as usize);
    }
    Ok(())
}

pub fn flush() {
    let target = window(LAST.load(SeqCst));
    let waiting = WAITING.swap(0, SeqCst);
    if waiting > 0 {
        settle(target, waiting as usize);
    }
}

pub fn text(state: &State, text: &str) -> Res<()> {
    let _held = state.typing()?;
    for unit in text.replace("\r\n", "\r").replace('\n', "\r").encode_utf16() {
        letter(state, unit, false, 0)?;
        letter(state, unit, true, 0)?;
    }
    flush();
    Ok(())
}

fn named(key: &str) -> Res<VIRTUAL_KEY> {
    let fixed = match key {
        "ctrl" => VK_CONTROL,
        "shift" => VK_SHIFT,
        "alt" => VK_MENU,
        "win" => VK_LWIN,
        "enter" | "return" => VK_RETURN,
        "tab" => VK_TAB,
        "escape" | "esc" => VK_ESCAPE,
        "backspace" => VK_BACK,
        "delete" => VK_DELETE,
        "insert" => VK_INSERT,
        "home" => VK_HOME,
        "end" => VK_END,
        "pageup" => VK_PRIOR,
        "pagedown" => VK_NEXT,
        "left" => VK_LEFT,
        "right" => VK_RIGHT,
        "up" => VK_UP,
        "down" => VK_DOWN,
        "space" => VK_SPACE,
        _ => VIRTUAL_KEY(0),
    };
    if fixed.0 != 0 {
        return Ok(fixed);
    }
    if let Some(number) = key.strip_prefix('f').and_then(|rest| rest.parse::<u16>().ok()).filter(|number| (1..=24).contains(number)) {
        return Ok(VIRTUAL_KEY(VK_F1.0 + number - 1));
    }
    let mut letters = key.encode_utf16();
    match (letters.next(), letters.next()) {
        (Some(letter), None) => {
            let code = unsafe { VkKeyScanW(letter) };
            if code == -1 { Err(format!("{key} is not on this keyboard")) } else { Ok(VIRTUAL_KEY(code as u16 & 0xff)) }
        }
        _ => Err(format!("{key} is not a key")),
    }
}

pub fn chord(state: &State, chord: &str) -> Res<()> {
    let front = root(state.front());
    let trapped = matches!(chord, "escape" | "esc" | "Escape") && stuck(front);
    let mut keys = chord.to_lowercase().split('+').map(named).collect::<Res<Vec<_>>>()?;
    let mut letters = chord.encode_utf16();
    if let (Some(letter), None) = (letters.next(), letters.next()) {
        let needs = unsafe { VkKeyScanW(letter) } >> 8;
        for (bit, held) in [(1, VK_SHIFT), (2, VK_CONTROL), (4, VK_MENU)] {
            if needs & bit != 0 {
                keys.insert(0, held);
            }
        }
    }
    let extended = |key: VIRTUAL_KEY| matches!(key, VK_HOME | VK_END | VK_PRIOR | VK_NEXT | VK_LEFT | VK_RIGHT | VK_UP | VK_DOWN | VK_INSERT | VK_DELETE);
    let _held = state.typing()?;
    let mut result = Ok(());
    for &one in &keys {
        result = result.and(key(state, one.0, 0, false, extended(one), 0));
    }
    for &one in keys.iter().rev() {
        result = result.and(key(state, one.0, 0, true, extended(one), 0));
    }
    if matches!(keys.as_slice(), [VK_MENU] | [VK_F10]) && !in_menu(front) && !unsafe { GetMenu(front) }.is_invalid() {
        settle(front, 1);
        if !stuck(front) {
            enter_menu(front)?;
        }
    }
    if trapped && stuck(front) {
        release(front)?;
    }
    result
}

pub fn mouse(state: &State, message: u32, data: u32, extra: usize) -> Res<HWND> {
    let point = state.cursor();
    let event = MSLLHOOKSTRUCT { pt: point, mouseData: data, flags: LLMHF_INJECTED, time: 0, dwExtraInfo: extra };
    if hooked(state, WH_MOUSE_LL, message, &event) {
        return Ok(HWND::default());
    }
    let under = at(point)?;
    if !matches!(message, WM_MOUSEMOVE | WM_MOUSEWHEEL | WM_MOUSEHWHEEL) {
        settle(under, 3);
    }
    let mut info = GUITHREADINFO { cbSize: size_of::<GUITHREADINFO>() as u32, ..Default::default() };
    let _ = unsafe { GetGUIThreadInfo(GetWindowThreadProcessId(under, None), &mut info) };
    let target = if info.hwndCapture.is_invalid() { under } else { info.hwndCapture };
    let held = [(1, 1), (2, 2), (4, 16)].iter().map(|&(key, bit)| if state.down(key) { bit } else { 0 }).sum::<usize>() | if state.down(0x10) { 4 } else { 0 } | if state.down(0x11) { 8 } else { 0 };
    let press = |key: usize, down: bool| state.shared.keys[key].store(if down { 0x80 } else { 0 }, SeqCst);
    let (key, down) = match message {
        WM_LBUTTONDOWN => (1, true),
        WM_LBUTTONUP => (1, false),
        WM_RBUTTONDOWN => (2, true),
        WM_RBUTTONUP => (2, false),
        WM_MBUTTONDOWN => (4, true),
        WM_MBUTTONUP => (4, false),
        WM_MOUSEWHEEL | WM_MOUSEHWHEEL => {
            post(target, message, (data as usize & 0xffff_0000) | held, pack(point.x, point.y))?;
            return Ok(target);
        }
        _ => (0, false),
    };
    let mut local = point;
    let _ = unsafe { ScreenToClient(target, &mut local) };
    if key == 0 {
        post(target, WM_MOUSEMOVE, held, pack(local.x, local.y))?;
        return Ok(target);
    }
    if down {
        activate(state, target);
        let zone = send(target, WM_NCHITTEST, 0, pack(point.x, point.y)).unwrap_or(HTCLIENT as usize) as u32;
        let command = match zone {
            HTCLOSE => Some(SC_CLOSE),
            HTMINBUTTON => Some(SC_MINIMIZE),
            HTMAXBUTTON => Some(if unsafe { IsZoomed(target) }.as_bool() { SC_RESTORE } else { SC_MAXIMIZE }),
            _ => None,
        };
        if let Some(command) = command {
            post(target, WM_SYSCOMMAND, command as usize, pack(point.x, point.y))?;
            return Ok(target);
        }
        if zone == HTMENU {
            open_menu(state, target, point)?;
            return Ok(target);
        }
        if zone != HTCLIENT && !is_menu(target) {
            post(target, WM_NCLBUTTONDOWN, zone as usize, pack(point.x, point.y))?;
            post(target, WM_NCLBUTTONUP, zone as usize, pack(point.x, point.y))?;
            return Ok(target);
        }
    }
    press(key, down);
    let bit = [0, 1, 2, 0, 16][key];
    post(target, message, if down { held | bit } else { held & !bit }, pack(local.x, local.y))?;
    settle(target, 1);
    Ok(target)
}

fn in_menu(window: HWND) -> bool {
    let thread = unsafe { GetWindowThreadProcessId(window, None) };
    let mut last = None;
    while let Ok(menu) = unsafe { FindWindowExW(None, last, windows::core::w!("#32768"), None) } {
        if unsafe { IsWindowVisible(menu).as_bool() && GetWindowThreadProcessId(menu, None) == thread } {
            return true;
        }
        last = Some(menu);
    }
    false
}

fn stuck(window: HWND) -> bool {
    let mut info = GUITHREADINFO { cbSize: size_of::<GUITHREADINFO>() as u32, ..Default::default() };
    let asked = unsafe { GetGUIThreadInfo(GetWindowThreadProcessId(window, None), &mut info) }.is_ok();
    asked && info.flags.contains(GUI_INMENUMODE) && !in_menu(window)
}

fn release(window: HWND) -> Res<()> {
    if !stuck(window) {
        return Ok(());
    }
    for _ in 0..10 {
        attached(window, || {
            let _ = unsafe { SetKeyboardState(&[0u8; 256]) };
        })?;
        post(window, WM_LBUTTONUP, 0, pack(-1, -1))?;
        post(window, WM_CANCELMODE, 0, LPARAM(0))?;
        settle(window, 3);
        if !stuck(window) {
            return Ok(());
        }
        sleep(Duration::from_millis(20));
    }
    Err("the app is stuck in its menu".into())
}

fn enter_menu(window: HWND) -> Res<()> {
    attached(window, || -> Res<()> {
        let _ = unsafe { SetKeyboardState(&[0u8; 256]) };
        post(window, WM_SYSCOMMAND, SC_KEYMENU as usize, LPARAM(0))?;
        settle(window, 1);
        Ok(())
    })?
}

fn open_menu(state: &State, window: HWND, point: POINT) -> Res<()> {
    let index = unsafe { MenuItemFromPoint(Some(window), GetMenu(window), point) };
    if index < 0 {
        return Err("no menu opens there".into());
    }
    for turn in 0..6 {
        if turn > 0 {
            state.shared.menu_retries.fetch_add(1, SeqCst);
        }
        release(window)?;
        enter_menu(window)?;
        for key in std::iter::repeat_n(VK_RIGHT, index as usize).chain([VK_DOWN]) {
            post(window, WM_KEYDOWN, key.0 as usize, LPARAM(1))?;
        }
        settle(window, index as usize + 1);
        for _ in 0..15 {
            if in_menu(window) {
                return Ok(());
            }
            sleep(Duration::from_millis(10));
        }
    }
    Err("the menu did not open".into())
}

pub fn click(state: &State, point: POINT, button: &str, count: i64) -> Res<HWND> {
    let (down, up, double) = match button {
        "left" => (WM_LBUTTONDOWN, WM_LBUTTONUP, WM_LBUTTONDBLCLK),
        "right" => (WM_RBUTTONDOWN, WM_RBUTTONUP, WM_RBUTTONDBLCLK),
        "middle" => (WM_MBUTTONDOWN, WM_MBUTTONUP, WM_MBUTTONDBLCLK),
        _ => return Err(format!("{button} is not a mouse button")),
    };
    let _held = state.typing()?;
    let first = reach(state, point)?;
    mouse(state, WM_MOUSEMOVE, 0, 0)?;
    for turn in 0..count.clamp(1, 3) {
        if turn == 1 {
            let mut local = point;
            let _ = unsafe { ScreenToClient(first, &mut local) };
            post(first, double, 1, pack(local.x, local.y))?;
        } else {
            mouse(state, down, 0, 0)?;
        }
        sleep(Duration::from_millis(8));
        if unsafe { IsWindow(Some(first)) }.as_bool() {
            let _ = mouse(state, up, 0, 0);
        }
    }
    Ok(first)
}

fn edges(zone: u32) -> Option<[i32; 4]> {
    Some(match zone {
        HTCAPTION => [1, 1, 1, 1],
        HTLEFT => [1, 0, 0, 0],
        HTRIGHT => [0, 0, 1, 0],
        HTTOP => [0, 1, 0, 0],
        HTBOTTOM => [0, 0, 0, 1],
        HTTOPLEFT => [1, 1, 0, 0],
        HTTOPRIGHT => [0, 1, 1, 0],
        HTBOTTOMLEFT => [1, 0, 0, 1],
        HTBOTTOMRIGHT => [0, 0, 1, 1],
        _ => return None,
    })
}

pub fn title_bar(point: POINT) -> Option<HWND> {
    let window = at(point).ok()?;
    let zone = send(window, WM_NCHITTEST, 0, pack(point.x, point.y))? as u32;
    matches!(zone, HTCAPTION | HTMINBUTTON | HTMAXBUTTON | HTCLOSE).then_some(window)
}

pub fn drag(state: &State, from: POINT, to: POINT) -> Res<()> {
    let _held = state.typing()?;
    let under = reach(state, from)?;
    let zone = send(under, WM_NCHITTEST, 0, pack(from.x, from.y)).unwrap_or(HTCLIENT as usize) as u32;
    if let Some([left, top, right, bottom]) = edges(zone) {
        let mut r = windows::Win32::Foundation::RECT::default();
        let _ = unsafe { GetWindowRect(under, &mut r) };
        let (x, y) = (to.x - from.x, to.y - from.y);
        let (left, top, right, bottom) = (r.left + left * x, r.top + top * y, r.right + right * x, r.bottom + bottom * y);
        activate(state, under);
        state.set_cursor(to);
        return unsafe { SetWindowPos(under, None, left, top, right - left, bottom - top, SWP_NOZORDER | SWP_NOACTIVATE) }.map_err(|error| error.to_string());
    }
    mouse(state, WM_MOUSEMOVE, 0, 0)?;
    mouse(state, WM_LBUTTONDOWN, 0, 0)?;
    for step in 1..=12 {
        sleep(Duration::from_millis(8));
        state.set_cursor(POINT { x: from.x + (to.x - from.x) * step / 12, y: from.y + (to.y - from.y) * step / 12 });
        mouse(state, WM_MOUSEMOVE, 0, 0)?;
    }
    sleep(Duration::from_millis(8));
    mouse(state, WM_LBUTTONUP, 0, 0).map(drop)
}

pub fn scroll(state: &State, point: POINT, notches: i64, across: bool) -> Res<()> {
    let _held = state.typing()?;
    reach(state, point)?;
    let delta = (notches.clamp(-100, 100) * WHEEL_DELTA as i64) as i16;
    mouse(state, if across { WM_MOUSEHWHEEL } else { WM_MOUSEWHEEL }, (delta as u16 as u32) << 16, 0).map(drop)
}

pub fn play(state: &State, events: &[INPUT]) {
    let Ok(_held) = state.typing() else {
        state.shared.lost_input.fetch_add(events.len() as u32, SeqCst);
        return;
    };
    for event in events {
        let played = match event.r#type {
            INPUT_KEYBOARD => {
                let one = unsafe { event.Anonymous.ki };
                let up = one.dwFlags.contains(KEYEVENTF_KEYUP);
                if one.dwFlags.contains(KEYEVENTF_UNICODE) {
                    letter(state, one.wScan, up, one.dwExtraInfo)
                } else {
                    let code = if one.dwFlags.contains(KEYEVENTF_SCANCODE) { unsafe { MapVirtualKeyW(one.wScan as u32, MAPVK_VSC_TO_VK_EX) as u16 } } else { one.wVk.0 };
                    key(state, code, one.wScan, up, one.dwFlags.contains(KEYEVENTF_EXTENDEDKEY), one.dwExtraInfo)
                }
            }
            INPUT_MOUSE => {
                let one = unsafe { event.Anonymous.mi };
                let has = |flag: MOUSE_EVENT_FLAGS| one.dwFlags.contains(flag);
                if has(MOUSEEVENTF_MOVE) {
                    let now = state.cursor();
                    let (width, height) = unsafe { (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)) };
                    state.set_cursor(if has(MOUSEEVENTF_ABSOLUTE) {
                        POINT { x: (one.dx as i64 * width as i64 / 65536) as i32, y: (one.dy as i64 * height as i64 / 65536) as i32 }
                    } else {
                        POINT { x: now.x + one.dx, y: now.y + one.dy }
                    });
                    let _ = mouse(state, WM_MOUSEMOVE, 0, one.dwExtraInfo);
                }
                for (flag, message) in [(MOUSEEVENTF_LEFTDOWN, WM_LBUTTONDOWN), (MOUSEEVENTF_LEFTUP, WM_LBUTTONUP), (MOUSEEVENTF_RIGHTDOWN, WM_RBUTTONDOWN), (MOUSEEVENTF_RIGHTUP, WM_RBUTTONUP), (MOUSEEVENTF_MIDDLEDOWN, WM_MBUTTONDOWN), (MOUSEEVENTF_MIDDLEUP, WM_MBUTTONUP)] {
                    if has(flag) {
                        let _ = mouse(state, message, 0, one.dwExtraInfo);
                    }
                }
                for (flag, message) in [(MOUSEEVENTF_WHEEL, WM_MOUSEWHEEL), (MOUSEEVENTF_HWHEEL, WM_MOUSEHWHEEL)] {
                    if has(flag) {
                        let _ = mouse(state, message, one.mouseData << 16, one.dwExtraInfo);
                    }
                }
                Ok(())
            }
            _ => Ok(()),
        };
        if played.is_err() {
            state.shared.lost_input.fetch_add(1, SeqCst);
        }
    }
    flush();
}

pub fn edit(window: HWND) -> Option<(String, String)> {
    if !class(window).eq_ignore_ascii_case("edit") {
        return None;
    }
    let length = send(window, WM_GETTEXTLENGTH, 0, LPARAM(0))?;
    let mut text = vec![0u16; length + 1];
    let count = send(window, WM_GETTEXT, text.len(), LPARAM(text.as_mut_ptr() as isize))?.min(length);
    let (mut start, mut end) = (0u32, 0u32);
    send(window, 0x00B0, &mut start as *mut u32 as usize, LPARAM(&mut end as *mut u32 as isize))?;
    let (start, end) = ((start as usize).min(count), (end as usize).min(count));
    Some((String::from_utf16_lossy(&text[..count]), String::from_utf16_lossy(&text[start..end])))
}
