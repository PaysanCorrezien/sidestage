use crate::{LEFTOVER, host, request, root, run};
use sidestage_core::Res;
use sidestage_core::state::born;
use serde_json::{Value, json};
use std::io::{BufRead, Write};
use std::path::PathBuf;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{CloseHandle, ERROR_INVALID_PARAMETER, WAIT_OBJECT_0};
use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE, WaitForSingleObject};

const LEAST_MEMORY: u64 = 500;
const ABOUT: &str = "You get a private Windows desktop for this session, with its own cursor, keyboard focus, shortcuts and clipboard. The operator does not see it and you cannot disturb them. It starts at your first desktop tool call and ends, with its apps, when the session ends or after 15 idle minutes. Start apps with launch or open_url, not from a shell: only those run on the private desktop. Prefer elements and invoke over guessing coordinates.";

fn tools() -> Value {
    let whole = json!({"type": "integer"});
    let text = json!({"type": "string"});
    let number = json!({"type": "number"});
    let tool = |name: &str, about: &str, properties: Value, required: &[&str]| json!({"name": name, "description": about, "inputSchema": {"type": "object", "properties": properties, "required": required}});
    json!([
        tool("screen_info", "Get this session's private screen: size, cursor, running processes and the private profile folder.", json!({}), &[]),
        tool("screenshot", "Take a screenshot of the private screen, or of one window by its handle from windows. The red arrow is your cursor. In a window screenshot, add the window's x and y to get screen coordinates.", json!({"hwnd": whole}), &[]),
        tool("click", "Click at a point, wait for the screen to settle, and report what appeared and disappeared in the front window. button is left, middle or right. count 2 is a double click.", json!({"x": whole, "y": whole, "button": text, "count": whole}), &["x", "y"]),
        tool("move", "Move the cursor without clicking.", json!({"x": whole, "y": whole}), &["x", "y"]),
        tool("drag", "Press at one point, move, and release at another.", json!({"x1": whole, "y1": whole, "x2": whole, "y2": whole}), &["x1", "y1", "x2", "y2"]),
        tool("type_text", "Type text into the focused field, and report which field that was and what it now holds.", json!({"text": text}), &["text"]),
        tool("key", "Press a key or a combination, such as Return, ctrl+c or alt+F4. For keys in order, use \"ctrl+a BackSpace\". Global shortcuts registered by your apps work too.", json!({"keys": text}), &["keys"]),
        tool("scroll", "Scroll at a point. direction is up, down, left or right.", json!({"x": whole, "y": whole, "direction": text, "amount": whole}), &["x", "y"]),
        tool("windows", "List the windows on the private screen, front to back, with their handle, title, place, and whether each is in front or minimized.", json!({}), &[]),
        tool("open_url", "Open a web page in a browser with a private profile.", json!({"url": text}), &["url"]),
        tool("launch", "Start an app and wait for its window. A program that ends without a window returns its exit code and output. Quote paths that contain spaces. {profile} becomes your private folder: give each app its own data folder there. env holds KEY=VALUE entries.", json!({"command": text, "env": {"type": "array", "items": text}, "folder": text}), &["command"]),
        tool("relaunch", "Close the app you last started with launch, optionally run a build command, start the app again with the same command, env and window place, and return a screenshot of its window with timings. Use it after each code change. folder is where the build runs. A failed build returns the end of its output. A build that takes longer than seconds (default 50, at most 600) keeps running: call relaunch again without a build to keep waiting. If the app asks about unsaved work, or stays in the tray, nothing happens unless force is set, which ends it and loses what is unsaved.", json!({"build": text, "folder": text, "seconds": number, "force": {"type": "boolean"}}), &[]),
        tool("wait", "Wait some seconds, at most 30.", json!({"seconds": number}), &[]),
        tool("wait_for", "Wait until some text appears in a control or window title of the front window, or, with gone, until it disappears. seconds is at most 30.", json!({"text": text, "gone": {"type": "boolean"}, "seconds": number}), &["text"]),
        tool("elements", "List the named controls of the front window, or of the window hwnd: id, name, kind, centre point, value and state. find keeps those whose name or value contains it. all adds unnamed ones.", json!({"hwnd": whole, "find": text, "all": {"type": "boolean"}}), &[]),
        tool("invoke", "Press, toggle, select, open or focus a control, by its exact name or its id from elements, wait for the screen to settle, and report what appeared and disappeared.", json!({"name": text, "hwnd": whole}), &["name"]),
        tool("set_value", "Replace the value of a field, by its exact name or its id from elements. For ordinary text, clicking and typing is closer to what a person does.", json!({"name": text, "value": text, "hwnd": whole}), &["name", "value"]),
        tool("quit", "Ask one of your apps to close, by pid, and report whether it really ended. force kills it if it has not ended after 4 seconds.", json!({"pid": whole, "force": {"type": "boolean"}}), &["pid"]),
        tool("output", "Read what an app started with launch printed, and its exit code if it ended.", json!({"pid": whole}), &["pid"]),
        tool("tray", "List the tray icons your apps have put up.", json!({}), &[]),
        tool("tray_click", "Click a tray icon from tray. button is left, right or double. Right usually opens a menu, whose items are returned.", json!({"icon": whole, "button": text}), &["icon"]),
        tool("read_text", "Read the text of the focused field or document.", json!({}), &[]),
        tool("read_clipboard", "Read the text on this session's private clipboard.", json!({}), &[]),
        tool("activate", "Bring a window to the front, by the handle from windows.", json!({"hwnd": whole}), &["hwnd"]),
        tool("place", "Move, resize, minimize, maximize or restore a window. state is minimized, maximized or normal. Leave out what should stay.", json!({"hwnd": whole, "x": whole, "y": whole, "width": whole, "height": whole, "state": text}), &["hwnd"]),
        tool("close", "Ask a window to close, by the handle from windows, and report whether it closed and whether its app still runs.", json!({"hwnd": whole}), &["hwnd"]),
    ])
}

fn split(line: &str) -> Vec<String> {
    let (mut parts, mut part, mut quoted, mut started) = (Vec::new(), String::new(), false, false);
    for letter in line.chars() {
        match letter {
            '"' => {
                quoted = !quoted;
                started = true;
            }
            ' ' | '\t' | '\n' if !quoted => {
                if std::mem::take(&mut started) {
                    parts.push(std::mem::take(&mut part));
                }
            }
            _ => {
                part.push(letter);
                started = true;
            }
        }
    }
    if started {
        parts.push(part);
    }
    parts
}

fn chord(keys: &str) -> String {
    let plain = |key: &str| match key.to_lowercase().as_str() {
        "control" => "ctrl".into(),
        "super" | "meta" => "win".into(),
        "page_up" | "prior" => "pageup".into(),
        "page_down" | "next" => "pagedown".into(),
        "kp_enter" => "enter".into(),
        _ => key.to_owned(),
    };
    keys.split('+').map(plain).collect::<Vec<_>>().join("+")
}

fn browser() -> Res<PathBuf> {
    let places = [("ProgramFiles", r"Google\Chrome\Application\chrome.exe"), ("ProgramFiles(x86)", r"Google\Chrome\Application\chrome.exe"), ("LOCALAPPDATA", r"Google\Chrome\Application\chrome.exe"), ("ProgramFiles(x86)", r"Microsoft\Edge\Application\msedge.exe"), ("ProgramFiles", r"Microsoft\Edge\Application\msedge.exe")];
    let found = places.iter().filter_map(|(base, rest)| Some(PathBuf::from(std::env::var_os(base)?).join(rest))).find(|path| path.is_file());
    found.ok_or("no Chrome or Edge is installed".into())
}

fn base64(data: &[u8]) -> String {
    const LETTERS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for part in data.chunks(3) {
        let bits = (part[0] as u32) << 16 | (*part.get(1).unwrap_or(&0) as u32) << 8 | *part.get(2).unwrap_or(&0) as u32;
        for index in 0..4 {
            out.push(if index <= part.len() { LETTERS[(bits >> (18 - 6 * index)) as usize & 63] as char } else { '=' });
        }
    }
    out
}

fn ended(process: u32, start: u64) -> bool {
    match unsafe { OpenProcess(PROCESS_SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION, false, process) } {
        Ok(handle) => {
            let known = born(handle);
            let ended = unsafe { WaitForSingleObject(handle, 0) } == WAIT_OBJECT_0 || (known != 0 && known != start);
            let _ = unsafe { CloseHandle(handle) };
            ended
        }
        Err(error) => error.code() == ERROR_INVALID_PARAMETER.to_hresult(),
    }
}

fn sweep() {
    let Some(entries) = root().ok().and_then(|root| std::fs::read_dir(root).ok()) else { return };
    for name in entries.flatten().filter_map(|entry| entry.file_name().into_string().ok()) {
        let owner = name.strip_prefix("mcp-").and_then(|rest| rest.split_once('-')).and_then(|(process, start)| Some((process.parse().ok()?, u64::from_str_radix(start, 16).ok()?)));
        let unfinished = root().is_ok_and(|root| root.join(&name).join(LEFTOVER).exists());
        if unfinished || owner.is_some_and(|(process, start)| ended(process, start)) {
            let _ = run(vec!["destroy".into(), name]);
        }
    }
}

struct Launched {
    command: Vec<String>,
    pid: Value,
}

struct Build {
    pid: Value,
    began: Instant,
    closed: Duration,
    place: Value,
}

struct Session {
    name: String,
    made: bool,
    last: Option<Launched>,
    build: Option<Build>,
}

impl Session {
    fn ready(&mut self) -> Res<()> {
        if request(&self.name, &json!({"op": "info"})).is_ok() {
            return Ok(());
        }
        let mut memory = MEMORYSTATUSEX { dwLength: size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
        unsafe { GlobalMemoryStatusEx(&mut memory) }.map_err(|error| error.to_string())?;
        let least = std::env::var("SIDESTAGE_LEAST_MB").ok().and_then(|least| least.parse().ok()).unwrap_or(LEAST_MEMORY);
        if memory.ullAvailPhys >> 20 < least {
            return Err(format!("only {} MB of memory is free, so no new desktop was started. Try again when other agents have finished.", memory.ullAvailPhys >> 20));
        }
        host::create(&self.name, Some(std::process::id()))?;
        if std::mem::replace(&mut self.made, true) {
            (self.last, self.build) = (None, None);
            return Err("Your old desktop had stopped, because it was idle or it crashed, so nothing was done. You now have a new one with no apps open and the same private folder: start your apps again.".into());
        }
        Ok(())
    }

    fn relaunch(&mut self, build: Option<&str>, folder: Option<&str>, patience: Duration, force: bool) -> Res<(Value, Option<Vec<u8>>)> {
        let call = |verb: &str, rest: Vec<String>| run([vec![verb.to_owned(), self.name.clone()], rest].concat());
        let last = self.last.as_ref().ok_or("start the app once with launch first")?;
        let began = Instant::now();
        if self.build.is_none() {
            let windows = call("windows", vec![])?;
            let place = windows["windows"].as_array().into_iter().flatten().find(|window| window["pid"] == last.pid && window["minimized"] == false).cloned().unwrap_or_default();
            match request(&self.name, &json!({"op": "quit", "pid": last.pid, "force": force, "wait_ms": if force { 1500 } else { 4000 }})) {
                Ok(reply) if reply["exited"] == true => {}
                Ok(reply) => return Err(format!("the app is still open, so nothing was built. It may be asking about unsaved work, or live on in the tray. Answer it, or call relaunch again with force to end it and lose what is unsaved. Its windows and tray icons: {} {}", reply["windows"], reply["tray"])),
                Err(error) if error.ends_with("is not running") => {}
                Err(error) => return Err(error),
            }
            let closed = began.elapsed();
            let mut pid = Value::Null;
            if let Some(build) = build {
                let script = root()?.join(&self.name).join("build.cmd");
                std::fs::write(&script, format!("@echo off\r\nchcp 65001 >nul\r\nset NoDefaultCurrentDirectoryInExePath=\r\n{build}\r\n")).map_err(|error| error.to_string())?;
                let mut command: Vec<String> = vec!["--no-wait".into(), "--plain".into()];
                command.extend(folder.into_iter().flat_map(|folder| ["--folder".to_owned(), folder.to_owned()]));
                command.extend(["--".into(), "cmd.exe".into(), "/d".into(), "/c".into(), script.to_string_lossy().into_owned()]);
                pid = call("launch", command)?["pid"].clone();
            }
            self.build = Some(Build { pid, began: Instant::now(), closed, place });
        } else if build.is_some() {
            return Err("the last build is still running; call relaunch without a build to wait for it".into());
        }
        let last = self.last.as_ref().ok_or("start the app once with launch first")?;
        let current = self.build.as_ref().ok_or("no build is running")?;
        let mut told = json!({"close_ms": current.closed.as_millis()});
        if !current.pid.is_null() {
            loop {
                let state = request(&self.name, &json!({"op": "output", "pid": current.pid}))?;
                let output = state["output"].as_str().unwrap_or("").trim_end().to_owned();
                match state["exit_code"].as_u64() {
                    Some(0) => break,
                    Some(code) => {
                        let took = current.began.elapsed().as_secs_f64();
                        self.build = None;
                        return Err(format!("the build failed with exit code {code} after {took:.1} s, and the app is closed. Fix it and call relaunch again. The end of the output:\n{output}"));
                    }
                    None if began.elapsed() > patience => return Ok((json!({"building": true, "seconds_so_far": current.began.elapsed().as_secs(), "output": output.chars().rev().take(600).collect::<Vec<_>>().into_iter().rev().collect::<String>(), "hint": "call relaunch again without a build to keep waiting"}), None)),
                    None => std::thread::sleep(Duration::from_millis(50)),
                }
            }
        }
        told["build_seconds"] = json!((current.began.elapsed().as_secs_f64() * 10.0).round() / 10.0);
        let place = current.place.clone();
        self.build = None;
        let opened = Instant::now();
        let started = request(&self.name, &json!({"op": "info"})).and_then(|_| run([vec!["launch".to_owned(), self.name.clone()], last.command.clone()].concat()))?;
        let window = started["window"].clone();
        if window.is_null() {
            return Err(format!("the app ended without a window: {started}"));
        }
        if place.is_object() {
            let mut body = place;
            body["op"] = json!("place");
            body["hwnd"] = window["hwnd"].clone();
            let _ = request(&self.name, &body);
        }
        match &mut self.last {
            Some(last) if started["related"] == true => last.pid = window["pid"].clone(),
            _ => self.last = None,
        }
        self.calm(self.names());
        told["window_ms"] = json!(opened.elapsed().as_millis());
        told["window"] = window.clone();
        let file = root()?.join(&self.name).join("screen.png");
        request(&self.name, &json!({"op": "screenshot", "file": file, "hwnd": window["hwnd"]}))?;
        Ok((told, Some(std::fs::read(&file).map_err(|error| error.to_string())?)))
    }

    fn calm(&self, mut last: Vec<String>) -> Vec<String> {
        let until = Instant::now() + Duration::from_millis(2500);
        loop {
            std::thread::sleep(Duration::from_millis(150));
            let now = self.names();
            let calm = now == last;
            last = now;
            if calm || Instant::now() > until {
                return last;
            }
        }
    }

    fn names(&self) -> Vec<String> {
        let reply = request(&self.name, &json!({"op": "names"})).unwrap_or_default();
        reply["names"].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_owned).collect()
    }

    fn focused(&self) -> Value {
        let now = request(&self.name, &json!({"op": "focused"})).unwrap_or_default();
        if now["focused"].is_null() { json!({"focused": "unknown; check with elements or a screenshot"}) } else { now }
    }

    fn changed(&self, act: impl FnOnce() -> Res<Value>) -> Res<Value> {
        let before = self.names();
        let mut reply = act()?;
        let after = self.calm(before.clone());
        let only = |here: &[String], there: &[String]| {
            let mut rest = there.to_vec();
            let new: Vec<String> = here.iter().filter(|one| match rest.iter().position(|other| other == *one) {
                Some(at) => {
                    rest.swap_remove(at);
                    false
                }
                None => true,
            }).cloned().collect();
            let more = new.len().saturating_sub(30);
            let mut shown: Vec<String> = new.into_iter().take(30).collect();
            if more > 0 {
                shown.push(format!("and {more} more"));
            }
            shown
        };
        let (appeared, gone) = (only(&after, &before), only(&before, &after));
        if appeared.is_empty() && gone.is_empty() {
            reply["changed"] = json!("no control appeared, disappeared or changed value");
            reply["focused"] = self.focused()["focused"].clone();
        } else {
            reply["appeared"] = json!(appeared);
            reply["disappeared"] = json!(gone);
        }
        Ok(reply)
    }

    fn act(&mut self, tool: &str, input: &Value) -> Res<Vec<Value>> {
        let text = |key: &str| input[key].as_str().map(str::to_owned).ok_or(format!("{key} is missing"));
        let whole = |key: &str| input[key].as_f64().map(|value| (value.round() as i64).to_string()).ok_or(format!("{key} is missing"));
        let or = |key: &str, usual: &str| input[key].as_str().unwrap_or(usual).to_owned();
        let call = |verb: &str, rest: Vec<String>| run([vec![verb.to_owned(), self.name.clone()], rest].concat());
        let done = |reply: Value| vec![json!({"type": "text", "text": if reply == json!({}) { "ok".into() } else { reply.to_string() }})];
        Ok(match tool {
            "screen_info" => {
                let info = call("info", vec![])?;
                done(json!({"width": info["width"], "height": info["height"], "cursor": info["cursor"], "processes": info["processes"], "profile": info["profile"]}))
            }
            "screenshot" => {
                let file = root()?.join(&self.name).join("screen.png");
                request(&self.name, &json!({"op": "screenshot", "file": file, "hwnd": input["hwnd"]}))?;
                let image = std::fs::read(&file).map_err(|error| error.to_string())?;
                vec![json!({"type": "image", "data": base64(&image), "mimeType": "image/png"})]
            }
            "click" => done(self.changed(|| call("click", vec![whole("x")?, whole("y")?, or("button", "left"), input["count"].as_i64().unwrap_or(1).to_string()]))?),
            "move" => done(call("move", vec![whole("x")?, whole("y")?])?),
            "drag" => done(call("drag", vec![whole("x1")?, whole("y1")?, whole("x2")?, whole("y2")?])?),
            "type_text" => {
                request(&self.name, &json!({"op": "type", "text": text("text")?}))?;
                done(self.focused())
            },
            "key" => {
                for keys in text("keys")?.split_whitespace() {
                    call("key", vec![chord(keys)])?;
                }
                done(self.focused())
            }
            "scroll" => {
                let amount = input["amount"].as_i64().unwrap_or(3);
                let (notches, across) = match or("direction", "down").as_str() {
                    "up" => (amount, false),
                    "down" => (-amount, false),
                    "left" => (-amount, true),
                    "right" => (amount, true),
                    other => return Err(format!("{other} is not a direction")),
                };
                done(request(&self.name, &json!({"op": "scroll", "x": input["x"], "y": input["y"], "notches": notches, "across": across}))?)
            }
            "windows" => done(call("windows", vec![])?),
            "open_url" => {
                let url = text("url")?;
                if !["http://", "https://", "file://"].iter().any(|start| url.starts_with(start)) {
                    return Err("url must start with http://, https:// or file://".into());
                }
                let program = browser()?.to_string_lossy().into_owned();
                done(call("launch", vec!["--".into(), program, r"--user-data-dir={profile}\browser".into(), "--no-first-run".into(), "--no-default-browser-check".into(), "--disable-component-update".into(), "--force-renderer-accessibility".into(), "--new-window".into(), url])?)
            }
            "launch" => {
                let env = input["env"].as_array().into_iter().flatten().filter_map(Value::as_str).flat_map(|pair| ["--env".to_owned(), pair.to_owned()]);
                let folder = input["folder"].as_str().into_iter().flat_map(|folder| ["--folder".to_owned(), folder.to_owned()]);
                let command: Vec<String> = env.chain(folder).chain(["--".to_owned()]).chain(split(&text("command")?)).collect();
                let mut started = call("launch", command.clone())?;
                let related = started["related"] == true;
                if let Some(started) = started.as_object_mut() {
                    started.remove("related");
                }
                if related {
                    self.build = None;
                    self.last = Some(Launched { command, pid: started["window"]["pid"].clone() });
                }
                done(started)
            }
            "relaunch" => {
                let seconds = input["seconds"].as_f64().unwrap_or(50.0).clamp(1.0, 600.0);
                let (told, image) = self.relaunch(input["build"].as_str(), input["folder"].as_str(), Duration::from_secs_f64(seconds), input["force"].as_bool().unwrap_or(false))?;
                let mut content = done(told);
                content.extend(image.map(|image| json!({"type": "image", "data": base64(&image), "mimeType": "image/png"})));
                content
            }
            "wait" => {
                std::thread::sleep(Duration::from_secs_f64(input["seconds"].as_f64().unwrap_or(1.0).clamp(0.0, 30.0)));
                done(json!({}))
            }
            "wait_for" => {
                let (wanted, gone) = (text("text")?, input["gone"].as_bool().unwrap_or(false));
                let until = Instant::now() + Duration::from_secs_f64(input["seconds"].as_f64().unwrap_or(10.0).clamp(0.0, 30.0));
                loop {
                    let titled = call("windows", vec![])?["windows"].as_array().into_iter().flatten().any(|window| window["title"].as_str().is_some_and(|title| title.to_lowercase().contains(&wanted.to_lowercase())));
                    let found = request(&self.name, &json!({"op": "elements", "find": wanted})).map(|reply| reply["elements"].clone());
                    let known = found.is_ok();
                    let found = found.unwrap_or_default();
                    let there = titled || found.as_array().is_some_and(|found| !found.is_empty());
                    if there != gone && (known || there) {
                        break done(json!({"found": found, "in_a_title": titled}));
                    }
                    if Instant::now() > until {
                        return Err(format!("{wanted} {} in time", if gone { "did not disappear" } else { "did not appear" }));
                    }
                    std::thread::sleep(Duration::from_millis(100));
                }
            }
            "elements" => done(request(&self.name, &json!({"op": "elements", "hwnd": input["hwnd"], "find": input["find"], "all": input["all"]}))?),
            "invoke" => done(self.changed(|| request(&self.name, &json!({"op": "invoke", "element": text("name")?, "hwnd": input["hwnd"]})))?),
            "place" => {
                let mut body = input.clone();
                body["op"] = json!("place");
                done(request(&self.name, &body)?)
            }
            "set_value" => done(request(&self.name, &json!({"op": "set_value", "element": text("name")?, "value": text("value")?, "hwnd": input["hwnd"]}))?),
            "quit" => done(request(&self.name, &json!({"op": "quit", "pid": input["pid"], "force": input["force"]}))?),
            "output" => done(request(&self.name, &json!({"op": "output", "pid": input["pid"]}))?),
            "tray" => done(request(&self.name, &json!({"op": "tray"}))?),
            "tray_click" => {
                let mut reply = self.changed(|| request(&self.name, &json!({"op": "tray_click", "icon": input["icon"], "button": input["button"]})))?;
                let windows = call("windows", vec![])?;
                if let Some(menu) = windows["windows"].as_array().into_iter().flatten().find(|window| window["class"] == "#32768") {
                    let items = request(&self.name, &json!({"op": "elements", "hwnd": menu["hwnd"]}))?;
                    reply = json!({"menu": menu["hwnd"], "items": items["elements"], "hint": "invoke an item by name with hwnd set to menu"});
                }
                done(reply)
            }
            "read_text" => done(call("text", vec![])?),
            "read_clipboard" => done(call("clipboard", vec![])?),
            "activate" => done(call(tool, vec![whole("hwnd")?])?),
            "close" => {
                let find = |windows: Value| windows["windows"].as_array().into_iter().flatten().find(|window| window["hwnd"] == input["hwnd"]).cloned();
                let pid = find(call("windows", vec![])?).map(|window| window["pid"].clone()).ok_or("that window is not on this desktop")?;
                call(tool, vec![whole("hwnd")?])?;
                let until = Instant::now() + Duration::from_secs(3);
                let mut open = true;
                while open && Instant::now() < until {
                    std::thread::sleep(Duration::from_millis(50));
                    open = find(call("windows", vec![])?).is_some();
                }
                std::thread::sleep(Duration::from_millis(200));
                let alive = request(&self.name, &json!({"op": "alive", "pid": pid}))?;
                done(json!({"window_open": open, "app_running": alive["alive"], "pid": pid, "tray": alive["tray"]}))
            }
            other => return Err(format!("there is no tool named {other}")),
        })
    }
}

pub fn serve() -> Res<Value> {
    sweep();
    let mut session = Session { name: format!("mcp-{}-{:x}", std::process::id(), born(unsafe { GetCurrentProcess() })), made: false, last: None, build: None };
    let mut out = std::io::stdout();
    for line in std::io::stdin().lock().lines() {
        let Ok(line) = line else { break };
        if line.trim().is_empty() {
            continue;
        }
        let answer = match serde_json::from_str::<Value>(&line) {
            Err(error) => json!({"jsonrpc": "2.0", "id": null, "error": {"code": -32700, "message": error.to_string()}}),
            Ok(message) if message.get("id").is_none() => continue,
            Ok(message) => {
                let input = &message["params"];
                let result = match message["method"].as_str().unwrap_or("") {
                    "initialize" => Ok(json!({"protocolVersion": input["protocolVersion"].as_str().unwrap_or("2025-06-18"), "capabilities": {"tools": {}}, "serverInfo": {"name": "sidestage", "version": env!("CARGO_PKG_VERSION")}, "instructions": ABOUT})),
                    "ping" => Ok(json!({})),
                    "tools/list" => Ok(json!({"tools": tools()})),
                    "tools/call" => {
                        let tool = input["name"].as_str().unwrap_or("");
                        let played = session.ready().and_then(|()| session.act(tool, &input["arguments"]));
                        Ok(match played {
                            Ok(content) => json!({"content": content}),
                            Err(error) => json!({"content": [{"type": "text", "text": error}], "isError": true}),
                        })
                    }
                    other => Err(json!({"code": -32601, "message": format!("{other} is not supported")})),
                };
                match result {
                    Ok(result) => json!({"jsonrpc": "2.0", "id": message["id"], "result": result}),
                    Err(error) => json!({"jsonrpc": "2.0", "id": message["id"], "error": error}),
                }
            }
        };
        if writeln!(out, "{answer}").and_then(|()| out.flush()).is_err() {
            break;
        }
    }
    if session.made {
        run(vec!["destroy".into(), session.name])?;
    }
    Ok(Value::Null)
}
