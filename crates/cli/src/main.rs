mod host;
mod mcp;
mod process;
mod screen;
mod ui;

use sidestage_core::state::{State, born};
use sidestage_core::{Res, wide};
use serde_json::{Value, json};
use std::io::{Read, Write};
use std::path::PathBuf;
use std::sync::atomic::Ordering::SeqCst;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{CloseHandle, HANDLE, WAIT_ABANDONED, WAIT_OBJECT_0};
use windows::Win32::System::StationsAndDesktops::*;
use windows::Win32::System::Threading::*;
use windows::core::PCWSTR;

const USAGE: &str = "sidestage create NAME
sidestage launch NAME [--env KEY=VALUE]... [--no-wait] [--plain] [--loose] [--folder PATH] -- PROGRAM [ARG]...   ({profile} expands to the private profile folder)
sidestage windows|info|text|elements|copy|paste|clipboard NAME
sidestage click NAME X Y [left|right|middle] [COUNT]
sidestage move NAME X Y
sidestage drag NAME X1 Y1 X2 Y2
sidestage scroll NAME X Y NOTCHES
sidestage type NAME TEXT
sidestage key NAME CHORD
sidestage invoke NAME ELEMENT
sidestage activate|close NAME HWND
sidestage place NAME HWND X Y WIDTH HEIGHT
sidestage screenshot NAME [FILE]
sidestage stop|destroy NAME
sidestage list
sidestage mcp";

pub fn root() -> Res<PathBuf> {
    let base = std::env::var_os("LOCALAPPDATA").ok_or("LOCALAPPDATA is not set")?;
    Ok(PathBuf::from(base).join("Sidestage"))
}

pub fn pipe(name: &str) -> String {
    format!(r"\\.\pipe\sidestage-{name}")
}

fn valid(name: &str) -> Res<()> {
    let plain = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-';
    if name.is_empty() || name.len() > 40 || name.starts_with('-') || !name.chars().all(plain) {
        return Err("a desktop name is 1 to 40 lowercase letters, digits or dashes".into());
    }
    Ok(())
}

fn exchange(name: &str, body: &Value) -> Res<Value> {
    let until = Instant::now() + Duration::from_secs(15);
    let mut file = loop {
        match std::fs::OpenOptions::new().read(true).write(true).open(pipe(name)) {
            Ok(file) => break file,
            Err(error) if error.raw_os_error() == Some(231) && Instant::now() < until => std::thread::sleep(Duration::from_millis(2)),
            Err(error) if error.raw_os_error() == Some(231) => return Err(format!("desktop {name} did not answer: it is busy")),
            Err(error) if error.raw_os_error() == Some(2) => return Err(format!("desktop {name} is not running")),
            Err(error) => return Err(error.to_string()),
        }
    };
    let mut line = serde_json::to_vec(body).map_err(|error| error.to_string())?;
    line.push(b'\n');
    file.write_all(&line).map_err(|error| error.to_string())?;
    let mut reply = Vec::new();
    let mut part = [0u8; 65536];
    while reply.last() != Some(&b'\n') {
        match file.read(&mut part) {
            Ok(0) => break,
            Ok(count) => reply.extend_from_slice(&part[..count]),
            Err(error) if error.raw_os_error() == Some(109) => break,
            Err(error) => return Err(error.to_string()),
        }
    }
    let reply: Value = serde_json::from_slice(&reply).map_err(|error| format!("desktop {name} gave no answer: {error}"))?;
    match reply.get("error").and_then(Value::as_str) {
        Some(error) => Err(error.into()),
        None => Ok(reply),
    }
}

pub fn request(name: &str, body: &Value) -> Res<Value> {
    let (sender, receiver) = std::sync::mpsc::channel();
    let (owned, body) = (name.to_owned(), body.clone());
    std::thread::spawn(move || sender.send(exchange(&owned, &body)));
    receiver.recv_timeout(Duration::from_secs(45)).unwrap_or_else(|_| Err(format!("desktop {name} did not answer in 45 seconds")))
}

pub struct Alone(HANDLE);

impl Drop for Alone {
    fn drop(&mut self) {
        let _ = unsafe { ReleaseMutex(self.0) };
        let _ = unsafe { CloseHandle(self.0) };
    }
}

pub fn alone(name: &str) -> Res<Alone> {
    let title = wide(&format!("Local\\sidestage-change-{name}"));
    let lock = unsafe { CreateMutexW(None, false, PCWSTR(title.as_ptr())) }.map_err(|error| error.to_string())?;
    match unsafe { WaitForSingleObject(lock, 60_000) } {
        WAIT_OBJECT_0 | WAIT_ABANDONED => Ok(Alone(lock)),
        _ => Err(format!("desktop {name} is still being created or destroyed")),
    }
}

fn end_host(name: &str) -> Res<()> {
    let state = State::open(&format!("sidestage-{name}"))?;
    let error = |error: windows::core::Error| error.to_string();
    unsafe {
        let host = OpenProcess(PROCESS_TERMINATE | PROCESS_SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION, false, state.shared.host.load(SeqCst)).map_err(error)?;
        let ended = if born(host) as i64 != state.shared.host_born.load(SeqCst) {
            Err(format!("the host of desktop {name} could not be identified"))
        } else {
            TerminateProcess(host, 1).map_err(error).and_then(|()| match WaitForSingleObject(host, 10_000) {
                WAIT_OBJECT_0 => Ok(()),
                _ => Err(format!("the host of desktop {name} did not end")),
            })
        };
        let _ = CloseHandle(host);
        ended
    }
}

pub const LEFTOVER: &str = "leftover";

pub fn clear(folder: &std::path::Path) -> Res<()> {
    let until = Instant::now() + Duration::from_secs(5);
    while folder.exists() {
        match std::fs::remove_dir_all(folder) {
            Ok(()) => break,
            Err(_) if Instant::now() < until => std::thread::sleep(Duration::from_millis(25)),
            Err(error) => {
                let _ = std::fs::write(folder.join(LEFTOVER), "");
                return Err(format!("{}: {error}", folder.display()));
            }
        }
    }
    Ok(())
}

fn vacated(name: &str) -> Res<()> {
    let title = wide(&format!("sidestage-{name}"));
    let until = Instant::now() + Duration::from_secs(10);
    while let Ok(desktop) = unsafe { OpenDesktopW(PCWSTR(title.as_ptr()), DESKTOP_CONTROL_FLAGS(0), false, 1) } {
        let _ = unsafe { CloseDesktop(desktop) };
        host::end_strays(name);
        if Instant::now() > until {
            return Err(format!("apps are still open on desktop {name}, so its files were kept"));
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    Ok(())
}

fn number(args: &[String], at: usize) -> Res<i64> {
    let text = args.get(at).ok_or(USAGE)?;
    text.parse().map_err(|_| format!("{text} is not a number"))
}

fn running() -> Res<Vec<String>> {
    let Ok(entries) = std::fs::read_dir(root()?) else { return Ok(Vec::new()) };
    let names = entries.flatten().filter_map(|entry| entry.file_name().into_string().ok());
    Ok(names.filter(|name| valid(name).is_ok()).collect())
}

pub fn run(args: Vec<String>) -> Res<Value> {
    let verb = args.first().ok_or(USAGE)?.as_str();
    if verb == "mcp" {
        return mcp::serve();
    }
    if verb == "list" {
        let all = running()?.into_iter().map(|name| match request(&name, &json!({"op": "info"})) {
            Ok(info) => info,
            Err(_) => json!({"name": name, "running": false}),
        });
        return Ok(Value::Array(all.collect()));
    }
    let name = args.get(1).ok_or(USAGE)?.clone();
    valid(&name)?;
    let rest = &args[2..];
    let body = match verb {
        "create" => {
            if name.starts_with("mcp-") {
                return Err("names that start with mcp- belong to MCP sessions".into());
            }
            return host::create(&name, None);
        }
        "serve" => return host::serve(&name, rest.first().and_then(|owner| owner.parse().ok())),
        "destroy" => {
            let _held = alone(&name)?;
            let folder = root()?.join(&name);
            let stopped = match request(&name, &json!({"op": "stop"})) {
                Ok(reply) => reply,
                Err(error) if error.ends_with("is not running") => json!({}),
                Err(error) if error.contains("did not answer") => {
                    end_host(&name)?;
                    json!({"forced": true})
                }
                Err(error) => return Err(error),
            };
            vacated(&name)?;
            return Ok(match clear(&folder) {
                Ok(()) => json!({"destroyed": name, "stopped": stopped}),
                Err(error) => json!({"destroyed": name, "stopped": stopped, "leftover": error}),
            });
        }
        "launch" => {
            let split = rest.iter().position(|arg| arg == "--").ok_or(USAGE)?;
            let mut environment = Vec::new();
            let mut wait = true;
            let mut plain = false;
            let mut loose = false;
            let mut folder = std::env::current_dir().ok();
            let mut flags = rest[..split].iter();
            while let Some(flag) = flags.next() {
                match flag.as_str() {
                    "--env" => environment.push(flags.next().ok_or(USAGE)?),
                    "--no-wait" => wait = false,
                    "--plain" => plain = true,
                    "--loose" => loose = true,
                    "--folder" => folder = Some(flags.next().ok_or(USAGE)?.into()),
                    _ => return Err(USAGE.into()),
                }
            }
            let began = Instant::now();
            let mut started = request(&name, &json!({"op": "launch", "command": &rest[split + 1..], "env": environment, "plain": plain, "loose": loose, "cwd": folder}))?;
            let before = started["before"].take();
            if let Some(started) = started.as_object_mut() {
                started.remove("before");
            }
            let pid = started["pid"].clone();
            let mut over = None;
            loop {
                if !wait {
                    break;
                }
                let fresh = request(&name, &json!({"op": "fresh", "before": before, "pid": pid, "any": began.elapsed() > Duration::from_secs(5)}))?;
                if fresh["exit_code"].is_u64() && over.is_none() {
                    over = Some(Instant::now());
                }
                if !fresh["window"].is_null() {
                    started["window"] = fresh["window"].clone();
                    started["related"] = fresh["related"].clone();
                    if over.is_some() && fresh["window"]["pid"] != pid {
                        started["note"] = json!(format!("The program you started has already ended. This window belongs to process {}, which may have been running before.", fresh["window"]["pid"]));
                    }
                    break;
                }
                if over.is_some_and(|over| over.elapsed() > Duration::from_millis(1200)) {
                    started["window"] = Value::Null;
                    started["exit_code"] = fresh["exit_code"].clone();
                    started["output"] = request(&name, &json!({"op": "output", "pid": pid}))?["output"].clone();
                    break;
                }
                if began.elapsed() > Duration::from_secs(30) {
                    return Err(format!("the app is running as process {pid} but opened no window in 30 seconds"));
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            started["ms"] = json!(began.elapsed().as_millis());
            return Ok(started);
        }
        "click" => json!({"op": "click", "x": number(rest, 0)?, "y": number(rest, 1)?, "button": rest.get(2).map_or("left", String::as_str), "count": if rest.len() > 3 { number(rest, 3)? } else { 1 }}),
        "move" => json!({"op": "move", "x": number(rest, 0)?, "y": number(rest, 1)?}),
        "drag" => json!({"op": "drag", "x": number(rest, 0)?, "y": number(rest, 1)?, "x2": number(rest, 2)?, "y2": number(rest, 3)?}),
        "scroll" => json!({"op": "scroll", "x": number(rest, 0)?, "y": number(rest, 1)?, "notches": number(rest, 2)?}),
        "type" => json!({"op": "type", "text": rest.first().ok_or(USAGE)?}),
        "key" => json!({"op": "key", "chord": rest.first().ok_or(USAGE)?}),
        "invoke" => json!({"op": "invoke", "element": rest.first().ok_or(USAGE)?}),
        "activate" | "close" => json!({"op": verb, "hwnd": number(rest, 0)?}),
        "place" => json!({"op": "place", "hwnd": number(rest, 0)?, "x": number(rest, 1)?, "y": number(rest, 2)?, "width": number(rest, 3)?, "height": number(rest, 4)?}),
        "screenshot" => {
            let file = match rest.first() {
                Some(file) => std::path::absolute(file).map_err(|error| error.to_string())?,
                None => root()?.join(&name).join("screen.png"),
            };
            json!({"op": "screenshot", "file": file})
        }
        "windows" | "info" | "text" | "elements" | "clipboard" | "copy" | "paste" | "stop" => json!({"op": verb}),
        _ => return Err(USAGE.into()),
    };
    request(&name, &body)
}

fn main() -> std::process::ExitCode {
    match run(std::env::args().skip(1).collect()) {
        Ok(Value::Null) => std::process::ExitCode::SUCCESS,
        Ok(reply) => {
            use std::io::Write;
            let _ = writeln!(std::io::stdout(), "{reply}");
            std::process::ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("{error}");
            std::process::ExitCode::FAILURE
        }
    }
}
