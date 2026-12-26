use sidestage_core::{Res, inject, wide};
use std::ffi::c_void;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::System::JobObjects::*;
use windows::Win32::System::StationsAndDesktops::OpenWindowStationW;
use windows::Win32::System::Threading::*;
use windows::core::{PCWSTR, PWSTR};

pub fn quote(arg: &str) -> String {
    if !arg.is_empty() && !arg.contains([' ', '\t', '"']) {
        return arg.into();
    }
    let mut out = String::from("\"");
    let mut slashes = 0;
    for c in arg.chars() {
        match c {
            '\\' => slashes += 1,
            '"' => {
                out.push_str(&"\\".repeat(slashes * 2 + 1));
                slashes = 0;
                out.push(c);
                continue;
            }
            _ => {
                out.push_str(&"\\".repeat(slashes));
                slashes = 0;
            }
        }
        if c != '\\' {
            out.push(c);
        }
    }
    out.push_str(&"\\".repeat(slashes * 2));
    out.push('"');
    out
}

pub struct Started {
    pub process: HANDLE,
    pub thread: HANDLE,
    pub pid: u32,
}

pub fn start(command: &[String], desktop: &str, env: &[(String, String)], cwd: Option<&str>, flags: PROCESS_CREATION_FLAGS, station: Option<HANDLE>, output: Option<HANDLE>) -> Res<Started> {
    let mut line = wide(&command.iter().map(|arg| quote(arg)).collect::<Vec<_>>().join(" "));
    let mut desk = if station.is_some() { wide(desktop) } else { wide(&format!("WinSta0\\{desktop}")) };
    let mut vars: std::collections::BTreeMap<String, String> = std::env::vars().collect();
    for (key, value) in env {
        vars.retain(|name, _| !name.eq_ignore_ascii_case(key));
        vars.insert(key.clone(), value.clone());
    }
    let mut block: Vec<u16> = vars.iter().flat_map(|(key, value)| wide(&format!("{key}={value}"))).collect();
    block.push(0);
    let folder = cwd.map(wide);
    let mut info = STARTUPINFOEXW::default();
    info.StartupInfo.cb = size_of::<STARTUPINFOEXW>() as u32;
    info.StartupInfo.lpDesktop = PWSTR(desk.as_mut_ptr());
    if let Some(output) = output {
        info.StartupInfo.dwFlags |= STARTF_USESTDHANDLES;
        info.StartupInfo.hStdOutput = output;
        info.StartupInfo.hStdError = output;
    }
    let handles: Vec<HANDLE> = station.into_iter().chain(output).collect();
    let mut length = 0;
    let _ = unsafe { InitializeProcThreadAttributeList(None, 1, None, &mut length) };
    let mut room = vec![0usize; length.div_ceil(size_of::<usize>())];
    if !handles.is_empty() {
        info.lpAttributeList = LPPROC_THREAD_ATTRIBUTE_LIST(room.as_mut_ptr() as *mut c_void);
        unsafe {
            InitializeProcThreadAttributeList(Some(info.lpAttributeList), 1, None, &mut length)
                .and_then(|()| UpdateProcThreadAttribute(info.lpAttributeList, 0, PROC_THREAD_ATTRIBUTE_HANDLE_LIST as usize, Some(handles.as_ptr() as *const c_void), size_of_val(handles.as_slice()), None, None))
        }
        .map_err(|error| error.to_string())?;
    }
    let mut out = PROCESS_INFORMATION::default();
    let made = unsafe {
        CreateProcessW(
            PCWSTR::null(),
            Some(PWSTR(line.as_mut_ptr())),
            None,
            None,
            !handles.is_empty(),
            flags | CREATE_UNICODE_ENVIRONMENT | EXTENDED_STARTUPINFO_PRESENT,
            Some(block.as_ptr() as *const c_void),
            folder.as_ref().map_or(PCWSTR::null(), |folder| PCWSTR(folder.as_ptr())),
            &info.StartupInfo,
            &mut out,
        )
    };
    if !handles.is_empty() {
        unsafe { DeleteProcThreadAttributeList(info.lpAttributeList) };
    }
    made.map_err(|error| format!("{}: {error}", command[0]))?;
    Ok(Started { process: out.hProcess, thread: out.hThread, pid: out.dwProcessId })
}

pub fn station_without_clipboard() -> Res<HANDLE> {
    let name = wide("WinSta0");
    let station = unsafe { OpenWindowStationW(PCWSTR(name.as_ptr()), true, 0xf037f & !(0x4 | 0x40)) }.map_err(|error| error.to_string())?;
    Ok(HANDLE(station.0))
}

pub struct Job(HANDLE);

impl Job {
    pub fn new() -> Res<Self> {
        let error = |error: windows::core::Error| error.to_string();
        unsafe {
            let job = CreateJobObjectW(None, None).map_err(error)?;
            let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
            limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            SetInformationJobObject(job, JobObjectExtendedLimitInformation, &limits as *const _ as *const c_void, size_of_val(&limits) as u32).map_err(error)?;
            Ok(Self(job))
        }
    }

    pub fn adopt(&self, started: &Started, shim: Option<&str>) -> Res<()> {
        unsafe {
            let held = AssignProcessToJobObject(self.0, started.process).map_err(|error| error.to_string());
            let held = held.and_then(|()| match shim {
                Some(_) if !inject::fits(started.process) => Err("only 64-bit apps can use the shim; add --plain to run without it".into()),
                Some(shim) => inject::load(started.process, shim),
                None => Ok(()),
            });
            if let Err(error) = held {
                let _ = TerminateProcess(started.process, 1);
                let _ = CloseHandle(started.thread);
                let _ = CloseHandle(started.process);
                return Err(format!("the app could not be contained: {error}"));
            }
            ResumeThread(started.thread);
            let _ = CloseHandle(started.thread);
        }
        Ok(())
    }

    pub fn owns(&self, process: HANDLE) -> bool {
        let mut inside = windows::core::BOOL::default();
        unsafe { IsProcessInJob(process, Some(self.0), &mut inside) }.is_ok() && inside.as_bool()
    }

    pub fn active(&self) -> Res<u32> {
        let mut info = JOBOBJECT_BASIC_ACCOUNTING_INFORMATION::default();
        let size = size_of_val(&info) as u32;
        unsafe { QueryInformationJobObject(Some(self.0), JobObjectBasicAccountingInformation, &mut info as *mut _ as *mut c_void, size, None) }.map_err(|error| error.to_string())?;
        Ok(info.ActiveProcesses)
    }

    pub fn end(&self) -> Res<(u32, u128)> {
        let began = Instant::now();
        let before = self.active()?;
        unsafe { TerminateJobObject(self.0, 1) }.map_err(|error| error.to_string())?;
        loop {
            match self.active()? {
                0 => return Ok((before, began.elapsed().as_millis())),
                left if began.elapsed() > Duration::from_secs(5) => return Err(format!("{left} processes are still ending")),
                _ => std::thread::sleep(Duration::from_millis(2)),
            }
        }
    }
}
