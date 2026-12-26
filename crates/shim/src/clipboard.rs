use crate::{fail, state};
use sidestage_core::input::send;
use sidestage_core::state::window;
use std::collections::HashMap;
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::sync::{LazyLock, Mutex};
use windows::Win32::Foundation::*;
use windows::Win32::Globalization::{CP_ACP, CP_OEMCP, MULTI_BYTE_TO_WIDE_CHAR_FLAGS, MultiByteToWideChar, WideCharToMultiByte};
use windows::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock};
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::WindowsAndMessaging::{IsWindow, WM_DESTROYCLIPBOARD, WM_RENDERFORMAT};
use windows::core::BOOL;

const TEXT: u32 = 1;
const OEM: u32 = 7;
const UNICODE: u32 = 13;
static CHANGED: AtomicBool = AtomicBool::new(false);
static GIVEN: LazyLock<Mutex<HashMap<(u32, u32), usize>>> = LazyLock::new(Default::default);
static KEPT: Mutex<Vec<(u32, usize)>> = Mutex::new(Vec::new());

fn mine() -> bool {
    state().shared.clip_thread.load(SeqCst) == unsafe { GetCurrentThreadId() }
}

unsafe extern "system" fn open(target: HWND) -> BOOL {
    if state().clip_take(unsafe { GetCurrentThreadId() }, target) {
        let sequence = state().shared.clip_empties.load(SeqCst);
        if let Ok(mut kept) = KEPT.lock() {
            kept.retain(|&(age, memory)| {
                age == sequence || unsafe { GlobalFree(Some(HGLOBAL(memory as *mut c_void))) }.is_err_and(|error| error.code().is_err())
            });
        }
        true.into()
    } else { fail(ERROR_ACCESS_DENIED) }
}

unsafe extern "system" fn close() -> BOOL {
    if !mine() {
        return fail(ERROR_CLIPBOARD_NOT_OPEN);
    }
    state().shared.clip_window.store(0, SeqCst);
    state().shared.clip_thread.store(0, SeqCst);
    if CHANGED.swap(false, SeqCst) {
        state().clip_tell();
    }
    true.into()
}

unsafe extern "system" fn empty() -> BOOL {
    if !mine() {
        return fail(ERROR_CLIPBOARD_NOT_OPEN);
    }
    let old = window(state().shared.clip_owner.load(SeqCst));
    if unsafe { IsWindow(Some(old)) }.as_bool() {
        send(old, WM_DESTROYCLIPBOARD, 0, LPARAM(0));
    }
    if !state().clip_empty(window(state().shared.clip_window.load(SeqCst))) {
        return fail(ERROR_BUSY);
    }
    CHANGED.store(true, SeqCst);
    true.into()
}

unsafe extern "system" fn set(format: u32, data: HANDLE) -> HANDLE {
    let own = unsafe { GetCurrentThreadId() };
    let stored = if data.is_invalid() {
        state().clip_put(own, format, None)
    } else if matches!(format, 2 | 3 | 9 | 14) {
        false
    } else {
        unsafe {
            let memory = HGLOBAL(data.0);
            let bytes = GlobalLock(memory) as *const u8;
            if bytes.is_null() {
                let _ = fail(ERROR_INVALID_HANDLE);
                return HANDLE::default();
            }
            let stored = state().clip_put(own, format, Some(std::slice::from_raw_parts(bytes, GlobalSize(memory))));
            let _ = GlobalUnlock(memory);
            if stored && let Ok(mut kept) = KEPT.lock() && !kept.iter().any(|&(_, known)| known == data.0 as usize) {
                kept.push((state().shared.clip_empties.load(SeqCst), data.0 as usize));
            }
            stored
        }
    };
    if !stored {
        let _ = fail(ERROR_CLIPBOARD_NOT_OPEN);
        return HANDLE::default();
    }
    CHANGED.store(true, SeqCst);
    data
}

fn units(bytes: &[u8]) -> Vec<u16> {
    bytes.as_chunks::<2>().0.iter().map(|pair| u16::from_le_bytes(*pair)).take_while(|&unit| unit != 0).collect()
}

fn fetch(format: u32) -> Option<Vec<u8>> {
    let known = state().clip_formats();
    if known.contains(&format) {
        if state().clip_waiting(format) {
            send(window(state().shared.clip_owner.load(SeqCst)), WM_RENDERFORMAT, format as usize, LPARAM(0));
            if state().clip_waiting(format) {
                return None;
            }
        }
        return state().clip_read(format);
    }
    let source = [UNICODE, TEXT, OEM].into_iter().find(|source| known.contains(source))?;
    let text = if source == UNICODE { units(&fetch(UNICODE)?) } else { widen(source, fetch(source)?) };
    match format {
        UNICODE => Some(text.into_iter().chain([0]).flat_map(u16::to_le_bytes).collect()),
        TEXT | OEM => {
            let mut bytes = vec![0u8; text.len() * 4 + 1];
            let page = if format == TEXT { CP_ACP } else { CP_OEMCP };
            let count = if text.is_empty() { 0 } else { unsafe { WideCharToMultiByte(page, 0, &text, Some(&mut bytes), None, None) } };
            bytes.truncate(count.max(0) as usize + 1);
            Some(bytes)
        }
        _ => None,
    }
}

fn widen(source: u32, mut text: Vec<u8>) -> Vec<u16> {
    text.truncate(text.iter().position(|&byte| byte == 0).unwrap_or(text.len()));
    if text.is_empty() {
        return Vec::new();
    }
    let mut wide = vec![0u16; text.len()];
    let page = if source == TEXT { CP_ACP } else { CP_OEMCP };
    let count = unsafe { MultiByteToWideChar(page, MULTI_BYTE_TO_WIDE_CHAR_FLAGS(0), &text, Some(&mut wide)) };
    wide.truncate(count.max(0) as usize);
    wide
}

unsafe extern "system" fn get(format: u32) -> HANDLE {
    if !mine() {
        let _ = fail(ERROR_CLIPBOARD_NOT_OPEN);
        return HANDLE::default();
    }
    let sequence = state().shared.clip_sequence.load(SeqCst);
    if let Some(&known) = GIVEN.lock().ok().as_ref().and_then(|given| given.get(&(sequence, format))) {
        return HANDLE(known as *mut c_void);
    }
    let Some(data) = fetch(format) else {
        let _ = fail(ERROR_NOT_FOUND);
        return HANDLE::default();
    };
    unsafe {
        let Ok(memory) = GlobalAlloc(GMEM_MOVEABLE, data.len().max(1)) else { return HANDLE::default() };
        let room = GlobalLock(memory) as *mut u8;
        if room.is_null() {
            let _ = GlobalFree(Some(memory));
            return HANDLE::default();
        }
        std::ptr::copy_nonoverlapping(data.as_ptr(), room, data.len());
        let _ = GlobalUnlock(memory);
        if let Ok(mut given) = GIVEN.lock() {
            let sequence = state().shared.clip_sequence.load(SeqCst);
            given.retain(|(old, _), stale| {
                let keep = *old == sequence;
                if !keep {
                    let _ = GlobalFree(Some(HGLOBAL(*stale as *mut c_void)));
                }
                keep
            });
            given.insert((sequence, format), memory.0 as usize);
        }
        HANDLE(memory.0)
    }
}

fn listed() -> Vec<u32> {
    let mut all = state().clip_formats();
    if all.iter().any(|format| matches!(*format, TEXT | OEM | UNICODE)) {
        for format in [UNICODE, TEXT, OEM] {
            if !all.contains(&format) {
                all.push(format);
            }
        }
    }
    all
}

unsafe extern "system" fn available(format: u32) -> BOOL {
    listed().contains(&format).into()
}

unsafe extern "system" fn count() -> i32 {
    listed().len() as i32
}

unsafe extern "system" fn each(format: u32) -> u32 {
    let all = listed();
    let next = if format == 0 { 0 } else { all.iter().position(|&known| known == format).map_or(all.len(), |at| at + 1) };
    unsafe { SetLastError(ERROR_SUCCESS) };
    all.get(next).copied().unwrap_or(0)
}

unsafe extern "system" fn priority(wanted: *const u32, length: i32) -> i32 {
    let all = listed();
    if all.is_empty() {
        return 0;
    }
    let wanted = unsafe { std::slice::from_raw_parts(wanted, length.max(0) as usize) };
    wanted.iter().find(|format| all.contains(format)).map_or(-1, |&format| format as i32)
}

unsafe extern "system" fn sequence() -> u32 {
    state().shared.clip_sequence.load(SeqCst)
}

unsafe extern "system" fn owner() -> HWND {
    window(state().shared.clip_owner.load(SeqCst))
}

unsafe extern "system" fn opener() -> HWND {
    window(state().shared.clip_window.load(SeqCst))
}

unsafe extern "system" fn listen(target: HWND) -> BOOL {
    let Some(_held) = state().locked() else { return fail(ERROR_BUSY) };
    match state().shared.listeners.iter().find(|slot| {
        let known = slot.load(SeqCst);
        known == 0 || known == target.0 as i64 || !unsafe { IsWindow(Some(window(known))) }.as_bool()
    }) {
        Some(slot) => {
            slot.store(target.0 as i64, SeqCst);
            true.into()
        }
        None => fail(ERROR_NOT_ENOUGH_MEMORY),
    }
}

unsafe extern "system" fn ignore(target: HWND) -> BOOL {
    let found = state().shared.listeners.iter().find(|slot| slot.load(SeqCst) == target.0 as i64);
    found.map(|slot| slot.store(0, SeqCst)).is_some().into()
}

unsafe extern "system" fn viewer(_: HWND) -> HWND {
    HWND::default()
}

unsafe extern "system" fn chain(_: HWND, _: HWND) -> BOOL {
    true.into()
}

pub fn detours() -> [(&'static str, *mut c_void); 17] {
    [
        ("OpenClipboard", open as *mut c_void),
        ("CloseClipboard", close as *mut c_void),
        ("EmptyClipboard", empty as *mut c_void),
        ("SetClipboardData", set as *mut c_void),
        ("GetClipboardData", get as *mut c_void),
        ("IsClipboardFormatAvailable", available as *mut c_void),
        ("CountClipboardFormats", count as *mut c_void),
        ("EnumClipboardFormats", each as *mut c_void),
        ("GetPriorityClipboardFormat", priority as *mut c_void),
        ("GetClipboardSequenceNumber", sequence as *mut c_void),
        ("GetClipboardOwner", owner as *mut c_void),
        ("GetOpenClipboardWindow", opener as *mut c_void),
        ("AddClipboardFormatListener", listen as *mut c_void),
        ("RemoveClipboardFormatListener", ignore as *mut c_void),
        ("SetClipboardViewer", viewer as *mut c_void),
        ("ChangeClipboardChain", chain as *mut c_void),
        ("GetClipboardViewer", owner_none as *mut c_void),
    ]
}

unsafe extern "system" fn owner_none() -> HWND {
    HWND::default()
}
