use crate::{Res, wide};
use std::sync::atomic::{AtomicI32, AtomicI64, AtomicU8, AtomicU32, Ordering::SeqCst};
use windows::Win32::Foundation::{FILETIME, WAIT_ABANDONED, WAIT_OBJECT_0, WAIT_TIMEOUT, CloseHandle, HANDLE, HWND, INVALID_HANDLE_VALUE, LPARAM, POINT};
use windows::Win32::System::Memory::{CreateFileMappingW, FILE_MAP_ALL_ACCESS, MEM_COMMIT, MapViewOfFile, PAGE_PROTECTION_FLAGS, PAGE_READWRITE, SEC_RESERVE, VirtualAlloc};
use windows::Win32::System::Threading::{CreateMutexW, GetCurrentProcess, GetProcessTimes, OpenThread, ReleaseMutex, THREAD_SYNCHRONIZE, WaitForSingleObject};
use windows::Win32::UI::Accessibility::NotifyWinEvent;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{BOOL, PCWSTR};

const CLIP_BYTES: usize = 64 << 20;

#[repr(C)]
pub struct Hotkey {
    pub thread: AtomicU32,
    pub window: AtomicI64,
    pub id: AtomicI32,
    pub modifiers: AtomicU32,
    pub key: AtomicU32,
}

#[repr(C)]
pub struct Hook {
    pub window: AtomicI64,
    pub kind: AtomicU32,
}

#[repr(C)]
pub struct Format {
    pub id: AtomicU32,
    pub waiting: AtomicU32,
    pub start: AtomicU32,
    pub size: AtomicU32,
}

#[repr(C)]
pub struct Tray {
    pub window: AtomicI64,
    pub id: AtomicU32,
    pub message: AtomicU32,
    pub version: AtomicU32,
    pub tip: [AtomicU32; 64],
}

#[repr(C)]
pub struct Shared {
    pub front: AtomicI64,
    pub x: AtomicI32,
    pub y: AtomicI32,
    pub keys: [AtomicU8; 256],
    pub hotkeys: [Hotkey; 256],
    pub hooks: [Hook; 128],
    pub listeners: [AtomicI64; 128],
    pub formats: [Format; 128],
    pub clip_thread: AtomicU32,
    pub clip_window: AtomicI64,
    pub clip_owner: AtomicI64,
    pub clip_sequence: AtomicU32,
    pub clip_used: AtomicU32,
    pub clip_empties: AtomicU32,
    pub host: AtomicU32,
    pub host_born: AtomicI64,
    pub lost_input: AtomicU32,
    pub alt_used: AtomicU32,
    pub menu_retries: AtomicU32,
    pub refused_children: AtomicU32,
    pub tray: [Tray; 32],
    pub shims: AtomicU32,
    pub skipped: AtomicU32,
    pub refused_switches: AtomicU32,
}

pub struct State {
    pub shared: &'static Shared,
    clip: *mut u8,
    lock: HANDLE,
    input: HANDLE,
}

unsafe impl Send for State {}
unsafe impl Sync for State {}

pub struct Held(HANDLE);

impl Drop for Held {
    fn drop(&mut self) {
        let _ = unsafe { ReleaseMutex(self.0) };
    }
}

pub fn window(value: i64) -> HWND {
    HWND(value as *mut _)
}

pub fn born(process: HANDLE) -> u64 {
    let mut times = [FILETIME::default(); 4];
    let [start, end, kernel, user] = &mut times;
    let known = unsafe { GetProcessTimes(process, start, end, kernel, user) }.is_ok();
    if known { (start.dwHighDateTime as u64) << 32 | start.dwLowDateTime as u64 } else { 0 }
}

fn alive(thread: u32) -> bool {
    match unsafe { OpenThread(THREAD_SYNCHRONIZE, false, thread) } {
        Ok(handle) => {
            let running = unsafe { WaitForSingleObject(handle, 0) } == WAIT_TIMEOUT;
            let _ = unsafe { CloseHandle(handle) };
            running
        }
        Err(_) => false,
    }
}

unsafe extern "system" fn first(candidate: HWND, found: LPARAM) -> BOOL {
    unsafe {
        let style = GetWindowLongPtrW(candidate, GWL_EXSTYLE) as u32;
        if IsWindowVisible(candidate).as_bool() && !IsIconic(candidate).as_bool() && style & (WS_EX_TOOLWINDOW.0 | WS_EX_NOACTIVATE.0) == 0 {
            *(found.0 as *mut HWND) = candidate;
            return false.into();
        }
    }
    true.into()
}

impl State {
    pub fn open(desktop: &str) -> Res<Self> {
        let error = |error: windows::core::Error| error.to_string();
        let name = |part: &str| wide(&format!("Local\\{desktop}-{part}"));
        unsafe {
            let title = name("state");
            let section = CreateFileMappingW(INVALID_HANDLE_VALUE, None, PAGE_READWRITE, 0, size_of::<Shared>() as u32, PCWSTR(title.as_ptr())).map_err(error)?;
            let view = MapViewOfFile(section, FILE_MAP_ALL_ACCESS, 0, 0, size_of::<Shared>());
            if view.Value.is_null() {
                return Err(windows::core::Error::from_thread().to_string());
            }
            let room = name("clip");
            let clip = CreateFileMappingW(INVALID_HANDLE_VALUE, None, PAGE_PROTECTION_FLAGS(PAGE_READWRITE.0 | SEC_RESERVE.0), 0, CLIP_BYTES as u32, PCWSTR(room.as_ptr())).map_err(error)?;
            let clip = MapViewOfFile(clip, FILE_MAP_ALL_ACCESS, 0, 0, CLIP_BYTES);
            if clip.Value.is_null() {
                return Err(windows::core::Error::from_thread().to_string());
            }
            let (lock, input) = (name("lock"), name("input"));
            Ok(Self {
                shared: &*(view.Value as *const Shared),
                clip: clip.Value as *mut u8,
                lock: CreateMutexW(None, false, PCWSTR(lock.as_ptr())).map_err(error)?,
                input: CreateMutexW(None, false, PCWSTR(input.as_ptr())).map_err(error)?,
            })
        }
    }

    pub fn reset(&self) {
        unsafe { std::ptr::write_bytes(self.shared as *const Shared as *mut u8, 0, size_of::<Shared>()) };
        self.shared.host_born.store(born(unsafe { GetCurrentProcess() }) as i64, SeqCst);
        self.shared.host.store(std::process::id(), SeqCst);
    }

    pub fn locked(&self) -> Option<Held> {
        match unsafe { WaitForSingleObject(self.lock, 5000) } {
            WAIT_OBJECT_0 => Some(Held(self.lock)),
            WAIT_ABANDONED => {
                self.clip_clear(HWND::default());
                Some(Held(self.lock))
            }
            _ => None,
        }
    }

    pub fn typing(&self) -> Res<Held> {
        match unsafe { WaitForSingleObject(self.input, 10_000) } {
            WAIT_OBJECT_0 => Ok(Held(self.input)),
            WAIT_ABANDONED => {
                self.shared.keys.iter().for_each(|key| key.store(0, SeqCst));
                Ok(Held(self.input))
            }
            _ => Err("another app is still sending input".into()),
        }
    }

    pub fn cursor(&self) -> POINT {
        POINT { x: self.shared.x.load(SeqCst), y: self.shared.y.load(SeqCst) }
    }

    pub fn set_cursor(&self, point: POINT) {
        let (width, height) = unsafe { (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)) };
        self.shared.x.store(point.x.clamp(0, width - 1), SeqCst);
        self.shared.y.store(point.y.clamp(0, height - 1), SeqCst);
    }

    pub fn down(&self, key: usize) -> bool {
        self.shared.keys[key & 0xff].load(SeqCst) != 0
    }

    pub fn front(&self) -> HWND {
        let known = window(self.shared.front.load(SeqCst));
        unsafe {
            if IsWindow(Some(known)).as_bool() && IsWindowVisible(known).as_bool() {
                let mut info = GUITHREADINFO { cbSize: size_of::<GUITHREADINFO>() as u32, ..Default::default() };
                let asked = GetGUIThreadInfo(GetWindowThreadProcessId(known, None), &mut info).is_ok();
                return if asked && !info.hwndActive.is_invalid() && IsWindowVisible(info.hwndActive).as_bool() { info.hwndActive } else { known };
            }
            let mut found = HWND::default();
            let _ = EnumWindows(Some(first), LPARAM(&mut found as *mut _ as isize));
            found
        }
    }

    pub fn set_front(&self, target: HWND) {
        let top = unsafe { GetAncestor(target, GA_ROOT) };
        if top.is_invalid() {
            return;
        }
        if self.shared.front.swap(top.0 as i64, SeqCst) != top.0 as i64 {
            unsafe { NotifyWinEvent(EVENT_SYSTEM_FOREGROUND, top, OBJID_WINDOW.0, 0) };
        }
    }

    pub fn add_hotkey(&self, thread: u32, target: HWND, id: i32, modifiers: u32, key: u32) -> bool {
        let Some(_held) = self.locked() else { return false };
        let modifiers = modifiers & 0xf;
        let live = |entry: &Hotkey| {
            let thread = entry.thread.load(SeqCst);
            thread != 0 && (alive(thread) || {
                entry.thread.store(0, SeqCst);
                false
            })
        };
        if self.shared.hotkeys.iter().any(|entry| live(entry) && entry.modifiers.load(SeqCst) == modifiers && entry.key.load(SeqCst) == key) {
            return false;
        }
        let Some(free) = self.shared.hotkeys.iter().find(|entry| entry.thread.load(SeqCst) == 0) else { return false };
        free.window.store(target.0 as i64, SeqCst);
        free.id.store(id, SeqCst);
        free.modifiers.store(modifiers, SeqCst);
        free.key.store(key, SeqCst);
        free.thread.store(thread, SeqCst);
        true
    }

    pub fn remove_hotkey(&self, thread: u32, target: HWND, id: i32) -> bool {
        let Some(_held) = self.locked() else { return false };
        let mine = |entry: &&Hotkey| entry.thread.load(SeqCst) == thread && entry.window.load(SeqCst) == target.0 as i64 && entry.id.load(SeqCst) == id;
        self.shared.hotkeys.iter().find(mine).map(|entry| entry.thread.store(0, SeqCst)).is_some()
    }

    pub fn clip_formats(&self) -> Vec<u32> {
        self.shared.formats.iter().map(|format| format.id.load(SeqCst)).take_while(|&id| id != 0).collect()
    }

    pub fn clip_waiting(&self, id: u32) -> bool {
        self.shared.formats.iter().any(|format| format.id.load(SeqCst) == id && format.waiting.load(SeqCst) != 0)
    }

    fn clip_clear(&self, owner: HWND) {
        self.shared.formats.iter().for_each(|format| format.id.store(0, SeqCst));
        self.shared.clip_used.store(0, SeqCst);
        self.shared.clip_empties.fetch_add(1, SeqCst);
        self.shared.clip_owner.store(owner.0 as i64, SeqCst);
        self.shared.clip_sequence.fetch_add(1, SeqCst);
    }

    pub fn clip_empty(&self, owner: HWND) -> bool {
        self.locked().map(|_held| self.clip_clear(owner)).is_some()
    }

    pub fn clip_put(&self, thread: u32, id: u32, data: Option<&[u8]>) -> bool {
        let Some(_held) = self.locked() else { return false };
        if self.shared.clip_thread.load(SeqCst) != thread {
            let mut owner = 0;
            unsafe { GetWindowThreadProcessId(window(self.shared.clip_owner.load(SeqCst)), Some(&mut owner)) };
            if owner != std::process::id() || !self.clip_waiting(id) {
                return false;
            }
        }
        let Some(format) = self.shared.formats.iter().find(|format| matches!(format.id.load(SeqCst), 0) || format.id.load(SeqCst) == id) else { return false };
        let rendered = data.is_some() && format.id.load(SeqCst) == id && format.waiting.load(SeqCst) != 0;
        if let Some(data) = data {
            let start = self.shared.clip_used.load(SeqCst) as usize;
            if data.len() > CLIP_BYTES - start {
                return false;
            }
            unsafe {
                let place = self.clip.add(start);
                if !data.is_empty() {
                    if VirtualAlloc(Some(place as *const _), data.len(), MEM_COMMIT, PAGE_READWRITE).is_null() {
                        return false;
                    }
                    std::ptr::copy_nonoverlapping(data.as_ptr(), place, data.len());
                }
            }
            self.shared.clip_used.store((start + data.len()).next_multiple_of(16).min(CLIP_BYTES) as u32, SeqCst);
            format.start.store(start as u32, SeqCst);
            format.size.store(data.len() as u32, SeqCst);
        }
        format.waiting.store(data.is_none() as u32, SeqCst);
        format.id.store(id, SeqCst);
        if !rendered {
            self.shared.clip_sequence.fetch_add(1, SeqCst);
        }
        true
    }

    pub fn clip_read(&self, id: u32) -> Option<Vec<u8>> {
        let _held = self.locked()?;
        let format = self.shared.formats.iter().find(|format| format.id.load(SeqCst) == id && format.waiting.load(SeqCst) == 0)?;
        let (start, size) = (format.start.load(SeqCst) as usize, format.size.load(SeqCst) as usize);
        (start + size <= CLIP_BYTES).then(|| unsafe { std::slice::from_raw_parts(self.clip.add(start), size) }.to_vec())
    }

    pub fn clip_take(&self, thread: u32, target: HWND) -> bool {
        let Some(_held) = self.locked() else { return false };
        let holder = self.shared.clip_thread.load(SeqCst);
        if holder != 0 && holder != thread && alive(holder) {
            return false;
        }
        self.shared.clip_thread.store(thread, SeqCst);
        self.shared.clip_window.store(target.0 as i64, SeqCst);
        true
    }

    pub fn clip_tell(&self) {
        for listener in &self.shared.listeners {
            let target = listener.load(SeqCst);
            if target != 0 {
                let _ = unsafe { PostMessageW(Some(window(target)), WM_CLIPBOARDUPDATE, Default::default(), Default::default()) };
            }
        }
    }
}
