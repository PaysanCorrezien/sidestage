use crate::process::{Job, start, station_without_clipboard};
use crate::{LEFTOVER, alone, clear, pipe, request, root, screen, ui::Ui};
use sidestage_core::state::{State, born};
use sidestage_core::{Res, input, wide};
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom, Write};
use std::os::windows::io::{AsRawHandle, FromRawHandle};
use std::path::PathBuf;
use std::sync::{Mutex, atomic::Ordering::SeqCst};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{CloseHandle, GetLastError, HANDLE_FLAG_INHERIT, SetHandleInformation, HANDLE, HWND, POINT, ERROR_PIPE_CONNECTED};
use windows::Win32::Globalization::{CP_OEMCP, MULTI_BYTE_TO_WIDE_CHAR_FLAGS, MultiByteToWideChar};
use windows::Win32::Storage::FileSystem::{FILE_FLAG_FIRST_PIPE_INSTANCE, FlushFileBuffers, PIPE_ACCESS_DUPLEX};
use windows::Win32::System::IO::CancelSynchronousIo;
use windows::Win32::System::Pipes::*;
use windows::Win32::System::StationsAndDesktops::*;
use windows::Win32::System::Diagnostics::ToolHelp::*;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::PCWSTR;

pub fn create(name: &str, owner: Option<u32>) -> Res<Value> {
    let began = Instant::now();
    let _held = alone(name)?;
    match request(name, &json!({"op": "info"})) {
        Ok(_) => return Err(format!("desktop {name} is already running")),
        Err(error) if error.ends_with("is not running") => {}
        Err(error) => return Err(format!("desktop {name} is already running but busy: {error}")),
    }
    let folder = root()?.join(name);
    if folder.join(LEFTOVER).exists() {
        clear(&folder)?;
    }
    std::fs::create_dir_all(folder.join("profile").join("temp")).map_err(|error| error.to_string())?;
    let desktop = format!("sidestage-{name}");
    let title = wide(&desktop);
    let handle = unsafe { CreateDesktopW(PCWSTR(title.as_ptr()), PCWSTR::null(), None, DESKTOP_CONTROL_FLAGS(0), 0x1ff, None) }.map_err(|error| format!("Windows refused a new desktop: {error}"))?;
    let made = began.elapsed();
    let own = std::env::current_exe().map_err(|error| error.to_string())?.to_string_lossy().into_owned();
    let mut command = vec![own, "serve".into(), name.into()];
    command.extend(owner.map(|owner| owner.to_string()));
    let host = start(&command, &desktop, &[], None, DETACHED_PROCESS | CREATE_BREAKAWAY_FROM_JOB, None, None).or_else(|_| start(&command, &desktop, &[], None, DETACHED_PROCESS, None, None))?;
    let ready = loop {
        if let Ok(info) = request(name, &json!({"op": "info"})) {
            break Ok(info);
        }
        if unsafe { WaitForSingleObject(host.process, 5) }.0 == 0 || began.elapsed() > Duration::from_secs(10) {
            break Err(format!("the host of desktop {name} did not start"));
        }
    };
    unsafe {
        let _ = CloseHandle(host.thread);
        let _ = CloseHandle(host.process);
        let _ = CloseDesktop(handle);
    }
    let mut info = ready?;
    info["desktop_ms"] = json!(made.as_secs_f64() * 1000.0);
    info["ready_ms"] = json!(began.elapsed().as_secs_f64() * 1000.0);
    Ok(info)
}

struct App {
    pid: u32,
    process: HANDLE,
    log: PathBuf,
}

struct Host {
    apps: Vec<App>,
    name: String,
    job: Job,
    station: HANDLE,
    state: State,
    shim: String,
    target: Option<HWND>,
    clip: String,
    ui: Ui,
}

fn window(value: HWND) -> Value {
    let r = screen::rect(value);
    json!({"hwnd": value.0 as i64, "pid": screen::pid(value), "title": screen::title(value), "class": screen::class(value), "x": r.left, "y": r.top, "width": r.right - r.left, "height": r.bottom - r.top})
}

impl Host {
    fn target(&mut self) -> Res<HWND> {
        match self.target.filter(|&window| unsafe { IsWindow(Some(window)) }.as_bool()) {
            Some(window) => Ok(window),
            None => {
                let first = *screen::windows().first().ok_or("this desktop has no window")?;
                self.target = Some(first);
                Ok(first)
            }
        }
    }

    fn shown(&mut self, body: &Value) -> Res<HWND> {
        match body["hwnd"].as_i64() {
            Some(value) => screen::windows().into_iter().find(|one| one.0 as i64 == value).ok_or("that window is not on this desktop".into()),
            None => {
                let front = self.state.front();
                if screen::windows().contains(&front) { Ok(front) } else { self.target().map(input::root) }
            }
        }
    }

    fn point(&mut self, body: &Value) -> Res<POINT> {
        let (width, height) = screen::size();
        let read = |key: &str, limit: i32| body[key].as_i64().filter(|&value| value >= 0 && value < limit as i64).map(|value| value as i32).ok_or(format!("{key} is off this {width}x{height} screen"));
        Ok(POINT { x: read("x", width)?, y: read("y", height)? })
    }

    fn launch(&mut self, body: &Value) -> Res<Value> {
        let folder = root()?.join(&self.name).join("profile");
        let profile = folder.to_string_lossy().into_owned();
        let fill = |value: &Value| value.as_str().map(|text| text.replace("{profile}", &profile));
        let command: Vec<String> = body["command"].as_array().into_iter().flatten().filter_map(fill).collect();
        if command.is_empty() {
            return Err("launch needs a program".into());
        }
        let temp = folder.join("temp").to_string_lossy().into_owned();
        let mut env: Vec<(String, String)> = vec![("TEMP".into(), temp.clone()), ("TMP".into(), temp), ("SIDESTAGE".into(), self.name.clone()), ("SIDESTAGE_PROFILE".into(), profile.clone())];
        for pair in body["env"].as_array().into_iter().flatten().filter_map(fill) {
            let (key, value) = pair.split_once('=').ok_or("--env takes KEY=VALUE")?;
            env.push((key.into(), value.into()));
        }
        if body["loose"].as_bool().unwrap_or(false) {
            env.push(("SIDESTAGE_LOOSE".into(), "1".into()));
        }
        let before = screen::windows();
        let logs = root()?.join(&self.name).join("logs");
        std::fs::create_dir_all(&logs).map_err(|error| error.to_string())?;
        let log = logs.join(format!("{}.txt", self.apps.len() + 1));
        let file = std::fs::File::create(&log).map_err(|error| error.to_string())?;
        let output = HANDLE(file.as_raw_handle());
        unsafe { SetHandleInformation(output, HANDLE_FLAG_INHERIT.0, HANDLE_FLAG_INHERIT) }.map_err(|error| error.to_string())?;
        let app = start(&command, &format!("sidestage-{}", self.name), &env, body["cwd"].as_str(), CREATE_SUSPENDED | CREATE_NEW_PROCESS_GROUP | CREATE_NO_WINDOW, Some(self.station), Some(output))?;
        self.job.adopt(&app, (!body["plain"].as_bool().unwrap_or(false)).then_some(self.shim.as_str()))?;
        self.apps.push(App { pid: app.pid, process: app.process, log });
        Ok(json!({"pid": app.pid, "before": before.iter().map(|window| window.0 as i64).collect::<Vec<_>>()}))
    }

    fn fresh(&mut self, body: &Value) -> Res<Value> {
        let before: Vec<i64> = body["before"].as_array().into_iter().flatten().filter_map(Value::as_i64).collect();
        let area = |window: &HWND| {
            let r = screen::rect(*window);
            (r.right - r.left) as i64 * (r.bottom - r.top) as i64
        };
        let least = if body["any"].as_bool().unwrap_or(false) { 0 } else { 20_000 };
        let pid = body["pid"].as_u64().unwrap_or(0) as u32;
        let code = self.ended(pid);
        let family = family(pid);
        let fresh: Vec<HWND> = screen::windows().into_iter().filter(|window| !before.contains(&(window.0 as i64)) && area(window) >= least).collect();
        let ours = fresh.iter().copied().filter(|&one| family.contains(&screen::pid(one))).max_by_key(area);
        let related = ours.is_some();
        let new = ours.or_else(|| if code.is_some() { fresh.iter().copied().max_by_key(area) } else { None });
        if new.is_some() {
            self.target = new;
            self.state.set_front(new.unwrap_or_default());
        }
        Ok(json!({"window": new.map(window), "related": related, "processes": self.job.active()?, "exit_code": code}))
    }

    fn ended(&self, pid: u32) -> Option<u32> {
        let app = self.apps.iter().rev().find(|app| app.pid == pid)?;
        let mut code = 0;
        let over = unsafe { WaitForSingleObject(app.process, 0) }.0 == 0 && unsafe { GetExitCodeProcess(app.process, &mut code) }.is_ok();
        over.then_some(code)
    }

    fn output(&self, pid: u32) -> Res<String> {
        let app = self.apps.iter().rev().find(|app| app.pid == pid).ok_or("only apps started with launch have output")?;
        let mut file = std::fs::File::open(&app.log).map_err(|error| error.to_string())?;
        let length = file.metadata().map_err(|error| error.to_string())?.len();
        let mut all = Vec::new();
        file.seek(SeekFrom::Start(length.saturating_sub(8000))).and_then(|_| file.take(8000).read_to_end(&mut all)).map_err(|error| error.to_string())?;
        let mut tail = &all[..];
        while tail.first().is_some_and(|byte| byte & 0xc0 == 0x80) {
            tail = &tail[1..];
        }
        if let Ok(text) = std::str::from_utf8(tail) {
            return Ok(text.into());
        }
        let mut wide = vec![0u16; tail.len()];
        let count = unsafe { MultiByteToWideChar(CP_OEMCP, MULTI_BYTE_TO_WIDE_CHAR_FLAGS(0), tail, Some(&mut wide)) };
        Ok(String::from_utf16_lossy(&wide[..count.max(0) as usize]))
    }

    fn icons(&self) -> Vec<Value> {
        let tip = |icon: &sidestage_core::state::Tray| String::from_utf16_lossy(&icon.tip.iter().map(|unit| unit.load(SeqCst) as u16).take_while(|&unit| unit != 0).collect::<Vec<_>>());
        let owner = |icon: &sidestage_core::state::Tray| sidestage_core::state::window(icon.window.load(SeqCst));
        let shown = self.state.shared.tray.iter().enumerate().filter(|(_, icon)| icon.window.load(SeqCst) != 0 && unsafe { IsWindow(Some(owner(icon))) }.as_bool());
        shown.map(|(index, icon)| json!({"icon": index, "tip": tip(icon), "pid": screen::pid(owner(icon))})).collect()
    }

    fn quit(&self, body: &Value) -> Res<Value> {
        let pid = body["pid"].as_u64().ok_or("quit needs a pid")? as u32;
        let process = unsafe { OpenProcess(PROCESS_SYNCHRONIZE | PROCESS_TERMINATE | PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }.map_err(|_| format!("process {pid} is not running"))?;
        let result = if unsafe { WaitForSingleObject(process, 0) }.0 == 0 {
            Ok(json!({"exited": true, "how": "it had already ended"}))
        } else if !self.job.owns(process) {
            Err(format!("process {pid} is not one of this desktop's apps"))
        } else {
            let gone = |wait: u32| unsafe { WaitForSingleObject(process, wait) }.0 == 0;
            for one in screen::windows().into_iter().filter(|&one| screen::pid(one) == pid) {
                let _ = unsafe { PostMessageW(Some(one), WM_CLOSE, Default::default(), Default::default()) };
            }
            let mut way = "closed";
            let mut over = gone(body["wait_ms"].as_u64().unwrap_or(4000).min(30_000) as u32);
            if !over && body["force"].as_bool().unwrap_or(false) {
                way = "killed";
                let _ = unsafe { TerminateProcess(process, 1) };
                over = gone(5000);
            }
            let left: Vec<Value> = screen::windows().into_iter().filter(|&one| screen::pid(one) == pid).map(window).collect();
            Ok(if over { json!({"exited": true, "how": way}) } else { json!({"exited": false, "windows": left, "tray": self.icons().into_iter().filter(|icon| icon["pid"] == pid).collect::<Vec<_>>(), "hint": "The app is still running. It may be asking a question in one of these windows. If it has a tray icon, right-click that with tray_click and invoke its quit item. force ends the app."}) })
        };
        let _ = unsafe { CloseHandle(process) };
        result
    }

    fn handle(&mut self, body: &Value) -> Res<Value> {
        let hwnd = || {
            let window = HWND(body["hwnd"].as_i64().unwrap_or(0) as *mut _);
            if screen::windows().contains(&window) || screen::minimized().contains(&window) { Ok(window) } else { Err("that window is not on this desktop".to_string()) }
        };
        match body["op"].as_str().unwrap_or("") {
            "info" => {
                let (width, height) = screen::size();
                Ok(json!({"name": self.name, "running": true, "pid": std::process::id(), "width": width, "height": height, "cursor": [self.state.cursor().x, self.state.cursor().y], "shims": self.state.shared.shims.load(SeqCst), "unshimmed_children": self.state.shared.skipped.load(SeqCst), "refused_children": self.state.shared.refused_children.load(SeqCst), "menu_retries": self.state.shared.menu_retries.load(SeqCst), "lost_input": self.state.shared.lost_input.load(SeqCst), "refused_switches": self.state.shared.refused_switches.load(SeqCst), "processes": self.job.active()?, "profile": root()?.join(&self.name).join("profile")}))
            }
            "launch" => self.launch(body),
            "quit" => self.quit(body),
            "output" => Ok(json!({"output": self.output(body["pid"].as_u64().unwrap_or(0) as u32)?, "exit_code": self.ended(body["pid"].as_u64().unwrap_or(0) as u32)})),
            "tray" => Ok(json!({"icons": self.icons()})),
            "tray_click" => {
                input::tray(&self.state, body["icon"].as_u64().ok_or("tray_click needs an icon")? as usize, body["button"].as_str().unwrap_or("left"))?;
                self.target = None;
                Ok(json!({}))
            }
            "set_value" => {
                let target = self.shown(body)?;
                self.ui.set_value(target, body["element"].as_str().unwrap_or(""), body["value"].as_str().unwrap_or(""))?;
                Ok(json!({}))
            }
            "fresh" => self.fresh(body),
            "windows" => {
                let front = self.state.front();
                let describe = |(one, minimized): (HWND, bool)| {
                    let mut told = window(one);
                    told["front"] = json!(one == front && !minimized);
                    told["minimized"] = json!(minimized);
                    told
                };
                let all = screen::windows().into_iter().map(|one| (one, false)).chain(screen::minimized().into_iter().map(|one| (one, true)));
                Ok(json!({"windows": all.map(describe).collect::<Vec<_>>()}))
            }
            "focused" => {
                let front = self.state.front();
                Ok(json!({"focused": self.ui.focused(front), "window": screen::title(front)}))
            }
            "alive" => {
                let pid = body["pid"].as_u64().unwrap_or(0) as u32;
                let alive = unsafe { OpenProcess(PROCESS_SYNCHRONIZE, false, pid) }.is_ok_and(|process| {
                    let running = unsafe { WaitForSingleObject(process, 0) }.0 != 0;
                    let _ = unsafe { CloseHandle(process) };
                    running
                });
                Ok(json!({"alive": alive, "tray": self.icons().into_iter().filter(|icon| icon["pid"] == pid).collect::<Vec<_>>()}))
            }
            "names" => {
                let titles = screen::windows().into_iter().map(|one| json!(format!("window: {}", screen::title(one))));
                let target = self.shown(body);
                let names = target.and_then(|target| self.ui.elements(target, "", false)).unwrap_or_default().into_iter().map(|one| {
                    let state: Vec<String> = ["value", "checked", "selected", "disabled"].iter().filter(|key| !one[**key].is_null()).map(|key| format!("{key}={}", one[*key])).collect();
                    json!(format!("{}: {} {}", one["kind"].as_str().unwrap_or(""), one["name"].as_str().unwrap_or(""), state.join(" ")).trim_end())
                });
                Ok(json!({"names": titles.chain(names).collect::<Vec<_>>()}))
            }
            "move" => {
                let point = self.point(body)?;
                self.state.set_cursor(point);
                input::mouse(&self.state, WM_MOUSEMOVE, 0, 0)?;
                Ok(json!({}))
            }
            "click" => {
                let point = self.point(body)?;
                if let (Some(bar), "left") = (input::title_bar(point), body["button"].as_str().unwrap_or("left")) {
                    self.state.set_cursor(point);
                    if self.ui.press_at(bar, point.x, point.y) {
                        return Ok(json!({"window": bar.0 as i64}));
                    }
                }
                let hit = input::click(&self.state, point, body["button"].as_str().unwrap_or("left"), body["count"].as_i64().unwrap_or(1))?;
                self.target = Some(hit);
                Ok(json!({"window": input::root(hit).0 as i64}))
            }
            "drag" => {
                let from = self.point(body)?;
                let to = self.point(&json!({"x": body["x2"], "y": body["y2"]}))?;
                input::drag(&self.state, from, to)?;
                Ok(json!({}))
            }
            "scroll" => {
                let point = self.point(body)?;
                input::scroll(&self.state, point, body["notches"].as_i64().unwrap_or(0), body["across"].as_bool().unwrap_or(false))?;
                Ok(json!({}))
            }
            "type" => {
                input::text(&self.state, body["text"].as_str().unwrap_or(""))?;
                Ok(json!({}))
            }
            "key" => {
                input::chord(&self.state, body["chord"].as_str().unwrap_or(""))?;
                Ok(json!({}))
            }
            "clipboard" => {
                let units = |bytes: Vec<u8>| bytes.as_chunks::<2>().0.iter().map(|pair| u16::from_le_bytes(*pair)).take_while(|&unit| unit != 0).collect::<Vec<_>>();
                let text = self.state.clip_read(13);
                Ok(json!({"text": text.map(|text| String::from_utf16_lossy(&units(text))), "formats": self.state.clip_formats()}))
            }
            "activate" => {
                let one = hwnd()?;
                input::activate(&self.state, one);
                self.target = Some(one);
                let front = self.state.front();
                if front != one && input::root(front) != one || !input::above_others(one) {
                    return Err(format!("the window did not come to the front; {:?} is in front", screen::title(front)));
                }
                Ok(json!({"front": screen::title(one)}))
            }
            "close" => {
                unsafe { PostMessageW(Some(hwnd()?), WM_CLOSE, Default::default(), Default::default()) }.map_err(|error| error.to_string())?;
                Ok(json!({}))
            }
            "place" => {
                let one = hwnd()?;
                let show = match body["state"].as_str() {
                    None => None,
                    Some("minimized") => Some(SW_SHOWMINNOACTIVE),
                    Some("maximized") => Some(SW_MAXIMIZE),
                    Some("normal") => Some(SW_RESTORE),
                    Some(other) => return Err(format!("{other} is not minimized, maximized or normal")),
                };
                if let Some(show) = show {
                    let _ = unsafe { ShowWindow(one, show) };
                }
                let r = screen::rect(one);
                let read = |key: &str, usual: i32| body[key].as_i64().map_or(usual, |value| value as i32);
                if ["x", "y", "width", "height"].iter().any(|key| body[key].is_i64()) {
                    unsafe { SetWindowPos(one, None, read("x", r.left), read("y", r.top), read("width", r.right - r.left), read("height", r.bottom - r.top), SWP_NOZORDER | SWP_NOACTIVATE) }.map_err(|error| error.to_string())?;
                }
                let mut told = window(one);
                told["minimized"] = json!(unsafe { IsIconic(one) }.as_bool());
                Ok(told)
            }
            "elements" => {
                let target = self.shown(body)?;
                Ok(json!({"window": screen::title(target), "elements": self.ui.elements(target, body["find"].as_str().unwrap_or(""), body["all"].as_bool().unwrap_or(false))?}))
            }
            "invoke" => {
                let target = self.shown(body)?;
                if screen::class(target) == "#32768" {
                    let wanted = body["element"].as_str().unwrap_or("");
                    let items = self.ui.elements(target, "", false)?;
                    let item = items.iter().find(|item| item["id"] == wanted || item["name"] == wanted).ok_or(format!("the menu has no item named {wanted}"))?;
                    if item["disabled"] == true {
                        return Err(format!("{wanted} is disabled"));
                    }
                    let point = self.point(item)?;
                    input::click(&self.state, point, "left", 1)?;
                    return Ok(json!({"done": "clicked"}));
                }
                Ok(json!({"done": self.ui.invoke(target, body["element"].as_str().unwrap_or(""))?}))
            }
            "text" => {
                let target = self.target()?;
                let focus = input::focus(target);
                let text = match input::edit(focus) {
                    Some(edit) => edit.0,
                    None => self.ui.text(input::root(target), focus)?,
                };
                Ok(json!({"text": text}))
            }
            "field" => {
                let root = hwnd()?;
                Ok(json!({"text": self.ui.text(root, root)?}))
            }
            "copy" => {
                let target = self.target()?;
                let focus = input::focus(target);
                self.clip = match input::edit(focus) {
                    Some(edit) => edit.1,
                    None => self.ui.selection(input::root(target), focus)?,
                };
                Ok(json!({"text": self.clip}))
            }
            "paste" => {
                let target = self.target()?;
                input::activate(&self.state, target);
                input::text(&self.state, &self.clip)?;
                Ok(json!({}))
            }
            "screenshot" => {
                let began = Instant::now();
                let file = body["file"].as_str().ok_or("screenshot needs a file")?;
                let only = match body["hwnd"].as_i64() {
                    Some(_) => Some(self.shown(body)?),
                    None => None,
                };
                let (path, cursor, single) = (file.to_owned(), self.state.cursor(), only.map(|only| only.0 as i64));
                let (sender, receiver) = std::sync::mpsc::channel();
                std::thread::spawn(move || sender.send(screen::capture(&path, cursor, single.map(|only| HWND(only as *mut _)))));
                let (width, height, count) = receiver.recv_timeout(Duration::from_secs(10)).map_err(|_| "an app is not responding, so its window could not be drawn; quit it with force")??;
                Ok(json!({"file": file, "width": width, "height": height, "windows": count, "ms": began.elapsed().as_secs_f64() * 1000.0}))
            }
            "stop" => {
                let (ended, ms) = self.job.end()?;
                Ok(json!({"stopped": self.name, "processes_ended": ended + end_strays(&self.name), "processes_left": 0, "ms": ms}))
            }
            other => Err(format!("{other} is not a desktop command")),
        }
    }
}

fn own_desktop() -> Option<String> {
    let mut text = [0u16; 128];
    unsafe {
        let desk = GetThreadDesktop(GetCurrentThreadId()).ok()?;
        GetUserObjectInformationW(HANDLE(desk.0), UOI_NAME, Some(text.as_mut_ptr() as *mut _), 256, None).ok()?;
    }
    Some(String::from_utf16_lossy(&text[..text.iter().position(|&unit| unit == 0)?]))
}

fn family(root: u32) -> Vec<u32> {
    let mut known = vec![root];
    let mut pairs = Vec::new();
    unsafe {
        let Ok(list) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else { return known };
        let mut entry = PROCESSENTRY32W { dwSize: size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        let mut more = Process32FirstW(list, &mut entry).is_ok();
        while more {
            pairs.push((entry.th32ProcessID, entry.th32ParentProcessID));
            more = Process32NextW(list, &mut entry).is_ok();
        }
        let _ = CloseHandle(list);
    }
    while let Some(&(child, _)) = pairs.iter().find(|(child, parent)| known.contains(parent) && !known.contains(child)) {
        known.push(child);
    }
    known
}

pub fn end_strays(name: &str) -> u32 {
    use std::os::windows::fs::MetadataExt;
    let Some(since) = root().ok().and_then(|root| std::fs::metadata(root.join(name)).ok()).map(|folder| folder.creation_time()) else { return 0 };
    let ids = |desktop: &str| {
        let title = wide(desktop);
        let desktop = unsafe { OpenDesktopW(PCWSTR(title.as_ptr()), DESKTOP_CONTROL_FLAGS(0), false, DESKTOP_READOBJECTS.0 | DESKTOP_ENUMERATE.0) }.ok()?;
        let found: std::collections::HashSet<u32> = sidestage_core::screen::on(Some(desktop)).into_iter().map(screen::pid).collect();
        let _ = unsafe { CloseDesktop(desktop) };
        Some(found)
    };
    let (Some(here), Some(shown)) = (ids(&format!("sidestage-{name}")), ids("Default")) else { return 0 };
    let mut ended = 0;
    for pid in here.difference(&shown).copied().filter(|&pid| pid != std::process::id() && pid != 0) {
        let Ok(process) = (unsafe { OpenProcess(PROCESS_TERMINATE | PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE, false, pid) }) else { continue };
        if born(process) > since && unsafe { TerminateProcess(process, 1) }.is_ok() {
            unsafe { WaitForSingleObject(process, 2000) };
            ended += 1;
        }
        let _ = unsafe { CloseHandle(process) };
    }
    ended
}

fn leave(name: &str, code: i32) -> ! {
    end_strays(name);
    std::process::exit(code)
}

pub fn serve(name: &str, owner: Option<u32>) -> Res<Value> {
    if own_desktop().is_none_or(|own| own != format!("sidestage-{name}")) {
        return Err("serve only runs on its own hidden desktop; use create".into());
    }
    let _ = unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    let used = std::sync::Arc::new(Mutex::new(Instant::now()));
    if owner.is_some() {
        let minutes = std::env::var("SIDESTAGE_IDLE_MINUTES").ok().and_then(|minutes| minutes.parse().ok()).unwrap_or(15.0);
        let limit = Duration::from_secs_f64(f64::clamp(minutes, 0.01, 1440.0) * 60.0);
        let (used, title) = (used.clone(), name.to_owned());
        std::thread::spawn(move || {
            let mut busy_since = None;
            loop {
                std::thread::sleep(limit.min(Duration::from_secs(5)));
                match used.try_lock() {
                    Ok(used) => {
                        busy_since = None;
                        if used.elapsed() > limit {
                            leave(&title, 0);
                        }
                    }
                    Err(_) if busy_since.get_or_insert_with(Instant::now).elapsed() > Duration::from_secs(180) => leave(&title, 1),
                    Err(_) => {}
                }
            }
        });
    }
    if let Some(owner) = owner {
        let owner = unsafe { OpenProcess(PROCESS_SYNCHRONIZE, false, owner) }.map_err(|error| error.to_string())?.0 as usize;
        let title = name.to_owned();
        std::thread::spawn(move || {
            unsafe { WaitForSingleObject(HANDLE(owner as *mut _), INFINITE) };
            std::thread::sleep(Duration::from_secs(3));
            leave(&title, 0);
        });
    }
    let address = wide(&pipe(name));
    let line = unsafe { CreateNamedPipeW(PCWSTR(address.as_ptr()), PIPE_ACCESS_DUPLEX | FILE_FLAG_FIRST_PIPE_INSTANCE, PIPE_TYPE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS, 1, 65536, 65536, 0, None) };
    if line.is_invalid() {
        return Err(windows::core::Error::from_thread().to_string());
    }
    let state = State::open(&format!("sidestage-{name}"))?;
    state.reset();
    let shim = std::env::current_exe().map_err(|error| error.to_string())?.with_file_name("sidestage_shim.dll").to_string_lossy().into_owned();
    let mut host = Host { apps: Vec::new(), name: name.into(), job: Job::new()?, station: station_without_clipboard()?, state, shim, target: None, clip: String::new(), ui: Ui::new()? };
    let mut stream = std::mem::ManuallyDrop::new(unsafe { std::fs::File::from_raw_handle(line.0) });
    let since = std::sync::Arc::new(Mutex::new(None::<Instant>));
    let mark = |at: Option<Instant>| *since.lock().unwrap_or_else(|broken| broken.into_inner()) = at;
    let own = unsafe { OpenThread(THREAD_TERMINATE, false, GetCurrentThreadId()) }.map_err(|error| error.to_string())?.0 as usize;
    let watched = since.clone();
    std::thread::spawn(move || loop {
        std::thread::sleep(Duration::from_millis(250));
        let began = watched.lock().unwrap_or_else(|broken| broken.into_inner());
        if began.is_some_and(|began| began.elapsed() > Duration::from_secs(5)) {
            let _ = unsafe { CancelSynchronousIo(HANDLE(own as *mut _)) };
        }
    });
    loop {
        unsafe {
            if ConnectNamedPipe(line, None).is_err() && GetLastError() != ERROR_PIPE_CONNECTED {
                let _ = DisconnectNamedPipe(line);
                continue;
            }
        }
        let mut text = String::new();
        let mut stopping = false;
        mark(Some(Instant::now()));
        let heard = BufReader::new((&*stream).take(8 << 20)).read_line(&mut text).is_ok();
        mark(None);
        if heard && text.ends_with('\n') {
            let reply = match serde_json::from_str::<Value>(&text) {
                Ok(body) => {
                    let mut busy = used.lock().unwrap_or_else(|broken| broken.into_inner());
                    let reply = host.handle(&body);
                    if body["op"] != "info" {
                        *busy = Instant::now();
                    }
                    drop(busy);
                    stopping = body["op"] == "stop" && reply.is_ok();
                    reply
                }
                Err(error) => Err(error.to_string()),
            };
            let mut reply = reply.unwrap_or_else(|error| json!({"error": error})).to_string();
            reply.push('\n');
            mark(Some(Instant::now()));
            if stream.write_all(reply.as_bytes()).is_ok() {
                let _ = unsafe { FlushFileBuffers(line) };
            }
            mark(None);
        }
        let _ = unsafe { DisconnectNamedPipe(line) };
        if stopping {
            std::process::exit(0);
        }
    }
}
