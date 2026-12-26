use crate::{Res, wide};
use std::ffi::c_void;
use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::System::Diagnostics::Debug::WriteProcessMemory;
use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
use windows::Win32::System::Memory::{MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, PAGE_READWRITE, VirtualAllocEx, VirtualFreeEx};
use windows::Win32::System::SystemInformation::{IMAGE_FILE_MACHINE, IMAGE_FILE_MACHINE_UNKNOWN};
use windows::Win32::System::Threading::{CreateRemoteThread, GetExitCodeThread, IsWow64Process2, WaitForSingleObject};
use windows::core::{s, w};

pub fn fits(process: HANDLE) -> bool {
    let mut kind = IMAGE_FILE_MACHINE::default();
    unsafe { IsWow64Process2(process, &mut kind, None) }.is_ok() && kind == IMAGE_FILE_MACHINE_UNKNOWN
}

pub fn load(process: HANDLE, library: &str) -> Res<()> {
    let error = |error: windows::core::Error| error.to_string();
    let path = wide(library);
    let bytes = path.len() * 2;
    unsafe {
        let room = VirtualAllocEx(process, None, bytes, MEM_COMMIT | MEM_RESERVE, PAGE_READWRITE);
        if room.is_null() {
            return Err(windows::core::Error::from_thread().to_string());
        }
        WriteProcessMemory(process, room, path.as_ptr() as *const c_void, bytes, None).map_err(error)?;
        let kernel = GetModuleHandleW(w!("kernel32.dll")).map_err(error)?;
        let load = GetProcAddress(kernel, s!("LoadLibraryW")).ok_or("LoadLibraryW is missing")?;
        let start: unsafe extern "system" fn(*mut c_void) -> u32 = std::mem::transmute(load);
        let thread = CreateRemoteThread(process, None, 0, Some(start), Some(room), 0, None).map_err(error)?;
        let waited = WaitForSingleObject(thread, 10_000);
        let mut code = 0;
        let read = GetExitCodeThread(thread, &mut code);
        let _ = CloseHandle(thread);
        if waited.0 != 0 {
            return Err("the shim did not finish loading".into());
        }
        let _ = VirtualFreeEx(process, room, 0, MEM_RELEASE);
        read.map_err(error)?;
        if code == 0 { Err("the shim was refused by the app".into()) } else { Ok(()) }
    }
}
