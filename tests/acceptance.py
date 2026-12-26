import ctypes as C, ctypes.wintypes as W, glob, json, os, pathlib, random, shutil, subprocess, sys, time

from client import ask, tool

HERE = pathlib.Path(__file__).resolve().parent
WORDS = "river stone amber quiet lantern forest signal copper meadow orbit velvet harbor winter saffron pixel anchor".split()
PAGE = """<title>0|0|0|0</title><body style="margin:0;font:20px sans-serif;background:COLOR"><h2 style="margin:8px">Agent NAME</h2>
<textarea id=t aria-label=editor spellcheck=false style="width:94%;height:330px;font-size:20px;margin:8px"></textarea><br>
<button id=b style="font-size:24px;margin:8px">Count</button><div id=s aria-label=list tabindex=0 style="height:150px;overflow:auto;margin:8px;background:#fff"></div><script>
let n=0;for(let i=0;i<400;i++)s.append(Object.assign(document.createElement('p'),{textContent:'NAME row '+i}));
const show=()=>{let h=7;for(const c of t.value)h=(h*31+c.codePointAt(0))%1000000007;document.title=[t.value.length,h,n,Math.round(s.scrollTop)].join('|')};
t.oninput=show;s.onscroll=show;b.onclick=()=>{n++;show()};show()</script>"""


def checksum(text):
    value = 7
    for letter in text:
        value = (value * 31 + ord(letter)) % 1000000007
    return value


class Agent:
    def __init__(self, name, seed, out):
        self.name, self.random, self.out = name, random.Random(seed), out
        self.log, self.count, self.pids, self.frame = [], 0, set(), 0

    def do(self, op, act, *args, **body):
        began = time.time()
        clock = time.perf_counter()
        try:
            result = act(*args, **body)
            ok, note = result is not False, None
        except Exception as error:
            result, ok, note = None, False, f"{type(error).__name__}: {error}"
        self.log.append({"t": began, "op": op, "ms": round((time.perf_counter() - clock) * 1000, 2), "ok": ok, **({"note": note} if note else {})})
        return result

    def send(self, op, **body):
        return self.do(op, lambda: ask(self.name, op=op, **body))

    def key(self, chord):
        self.send("key", chord=chord)

    def until(self, op, test, seconds=5):
        def wait():
            end = time.perf_counter() + seconds
            while time.perf_counter() < end:
                if test():
                    return True
                time.sleep(0.004)
            return False
        return self.do(op, wait)

    def copied(self, text):
        self.key("ctrl+c")
        self.until("copy", lambda: ask(self.name, op="clipboard")["text"] == text)

    def windows(self):
        found = ask(self.name, op="windows")["windows"]
        self.pids.update(window["pid"] for window in found)
        return found

    def element(self, *names, seconds=10):
        end = time.perf_counter() + seconds
        while time.perf_counter() < end:
            for element in ask(self.name, op="elements")["elements"]:
                if element["name"] in names:
                    return element
            time.sleep(0.1)
        raise RuntimeError(f"{names} not found")

    def sentence(self):
        self.count += 1
        return f"{self.name}#{self.count:04d} " + " ".join(self.random.choices(WORDS, k=self.random.randint(2, 5)))

    def picture(self):
        self.frame += 1
        file = self.out / self.name / f"{self.frame:04d}.png"
        file.parent.mkdir(parents=True, exist_ok=True)
        self.send("screenshot", file=str(file))

    def launch(self, *command, env=()):
        started = self.do("launch", tool, "launch", self.name, *[part for pair in env for part in ("--env", pair)], "--", *command)
        if not started:
            raise RuntimeError(self.log[-1]["note"])
        self.pids.add(started["pid"])
        return started["window"]


class Notepad:
    def __init__(self, agent, x=80, y=60, width=1000, height=620):
        self.agent, self.lines = agent, [""]
        folder = agent.out / "notepad"
        self.window = agent.launch(folder / "notepad.exe")
        ask(agent.name, op="place", hwnd=self.window["hwnd"], x=x, y=y, width=width, height=height)
        self.x, self.y = x + width // 2, y + height // 2 + 40
        time.sleep(0.2)
        agent.send("click", x=self.x, y=self.y)

    def focus(self):
        ask(self.agent.name, op="activate", hwnd=self.window["hwnd"])
        self.agent.send("click", x=self.x, y=self.y)

    def text(self):
        return ask(self.agent.name, op="text")["text"]

    def check(self):
        whole = "\r\n".join(self.lines)
        if not self.agent.until("verify", lambda: self.text() == whole):
            self.agent.log[-1]["note"] = f"got {self.text()[-80:]!r} wanted {whole[-80:]!r}"
            self.lines = self.text().split("\r\n")

    def step(self):
        agent, move = self.agent, self.agent.random.random()
        if move < 0.4:
            line = agent.sentence()
            agent.key("ctrl+end")
            agent.send("type", text=line + "\n")
            self.lines[-1] += line
            self.lines.append("")
            self.check()
        elif move < 0.6:
            line = agent.sentence()
            agent.key("ctrl+end")
            agent.send("type", text="draft to replace")
            agent.key("shift+home")
            agent.send("type", text=line)
            self.lines[-1] = line
            self.check()
        elif move < 0.72:
            if agent.random.random() < 0.5:
                agent.key(agent.random.choice(["alt+f", "alt+e", "alt+o"]))
            else:
                bar = agent.element("Fichier", "File")
                agent.send("click", x=bar["x"], y=bar["y"])
            agent.until("menu", lambda: any(window["class"] == "#32768" for window in agent.windows()))
            agent.key("down")
            agent.key("escape")
            agent.key("escape")
            agent.until("menu closed", lambda: not any(window["class"] == "#32768" for window in agent.windows()))
        elif move < 0.82:
            agent.send("scroll", x=self.x, y=self.y, notches=agent.random.choice([-3, 3]))
        elif move < 0.92 and self.lines[-1]:
            agent.key("ctrl+end")
            agent.key("shift+home")
            agent.copied(self.lines[-1])
            agent.key("end")
            agent.key("ctrl+v")
            self.lines[-1] += self.lines[-1]
            self.check()
        else:
            agent.send("click", x=self.x + agent.random.randint(-200, 200), y=self.y + agent.random.randint(-100, 100))


class Chromium:
    def __init__(self, agent, x=60, y=40, width=1100, height=860):
        self.agent, self.value, self.clicks = agent, "", 0
        page = agent.out / f"{agent.name}.html"
        page.write_text(PAGE.replace("NAME", agent.name).replace("COLOR", agent.random.choice(["#fde2e2", "#dff0ff", "#e5f8df", "#fff3cf", "#eee2ff"])))
        self.window = agent.launch(browser(), r"--user-data-dir={profile}\chromium", "--no-first-run", "--no-default-browser-check", "--force-renderer-accessibility", f"--window-position={x},{y}", f"--window-size={width},{height}", "--app=" + page.as_uri())
        agent.until("page", lambda: self.state() == ["0", "7", "0", "0"], 20)
        self.editor, self.button, self.list = (agent.element(name) for name in ("editor", "Count", "list"))
        agent.send("click", x=self.editor["x"], y=self.editor["y"])

    def state(self):
        title = next((window["title"] for window in self.agent.windows() if window["hwnd"] == self.window["hwnd"]), "")
        return title.split("|")

    def focus(self):
        ask(self.agent.name, op="activate", hwnd=self.window["hwnd"])
        self.agent.send("click", x=self.editor["x"], y=self.editor["y"])

    def check(self):
        wanted = [str(len(self.value)), str(checksum(self.value)), str(self.clicks)]
        if not self.agent.until("verify", lambda: self.state()[:3] == wanted):
            self.agent.log[-1]["note"] = f"got {self.state()} wanted {wanted}"
            self.reset()

    def reset(self):
        self.focus()
        self.agent.key("ctrl+a")
        self.agent.key("delete")
        self.value = ""
        time.sleep(0.3)
        self.clicks = int(self.state()[2])

    def step(self):
        agent, move = self.agent, self.agent.random.random()
        if move < 0.45:
            line = agent.sentence()
            agent.key("ctrl+end")
            agent.send("type", text=line + "\n")
            self.value += line + "\n"
            self.check()
        elif move < 0.6:
            line = agent.sentence()
            agent.key("ctrl+a")
            agent.send("type", text=line)
            self.value = line
            self.check()
        elif move < 0.75:
            agent.send("click", x=self.button["x"], y=self.button["y"])
            self.clicks += 1
            self.check()
            agent.send("click", x=self.editor["x"], y=self.editor["y"])
        elif move < 0.88:
            before = self.state()[3]
            down = int(before) < 6000
            agent.send("scroll", x=self.list["x"], y=self.list["y"], notches=-2 if down else 5)
            agent.until("scrolled", lambda: self.state()[3] != before)
        else:
            count = len(agent.windows())
            agent.send("click", x=self.editor["x"], y=self.editor["y"], button="right")
            agent.until("menu", lambda: len(agent.windows()) > count)
            agent.key("escape")
            if not agent.until("menu closed", lambda: len(agent.windows()) <= count, 1.5):
                agent.log[-1].update(ok=True, op="menu closed by click")
                agent.send("click", x=self.editor["x"], y=self.editor["y"])


class Charmap:
    def __init__(self, agent):
        self.agent, self.value = agent, ""
        self.window = agent.launch("charmap.exe")
        self.pick = agent.element("Sélectionner", "Select")
        fields = [element for element in ask(agent.name, op="elements")["elements"] if element["kind"].lower() in ("modifier", "edit", "document")]
        self.field = max(fields, key=lambda element: element["y"])
        self.grid = (self.window["x"] + 60, self.window["y"] + 90)
        self.focus()

    def focus(self):
        self.agent.send("click", x=self.field["x"], y=self.field["y"])

    def text(self):
        return ask(self.agent.name, op="field", hwnd=self.window["hwnd"])["text"].rstrip("\r")

    def explain(self):
        windows = [(one["class"], one["title"], one["x"], one["y"]) for one in self.agent.windows()]
        self.agent.log[-1]["note"] = f"field {self.text()!r} clipboard {ask(self.agent.name, op='clipboard')} windows {windows}"
        self.agent.picture()

    def step(self):
        agent, move = self.agent, self.agent.random.random()
        if move < 0.2:
            self.focus()
            agent.key("ctrl+a")
            agent.key("delete")
            agent.send("click", x=self.pick["x"], y=self.pick["y"])
            agent.until("select button", lambda: len(self.text()) == 1) or self.explain()
        elif move < 0.7:
            self.focus()
            line = agent.sentence()[:40]
            agent.key("ctrl+a")
            agent.send("type", text=line)
            agent.until("verify", lambda: self.text() == line) or self.explain()
        elif move < 0.85:
            agent.send("click", x=self.grid[0] + 20 * agent.random.randint(0, 15), y=self.grid[1] + 20 * agent.random.randint(0, 6))
        else:
            agent.send("scroll", x=self.grid[0], y=self.grid[1], notches=agent.random.choice([-2, 2]))


class Notes:
    def __init__(self, agent):
        self.agent, self.notes, self.dark = agent, [], False
        folder = agent.out / "notes"
        self.window = agent.launch(folder / "Notes.exe", "{profile}/notes.txt")
        self.field, self.add, self.theme = (agent.element(name) for name in ("New note", "Add note", "Dark"))

    def shown(self):
        return [one["name"] for one in ask(self.agent.name, op="elements")["elements"]]

    def step(self):
        agent, move = self.agent, self.agent.random.random()
        if move < 0.75:
            line = agent.sentence()
            agent.send("click", x=self.field["x"], y=self.field["y"])
            agent.send("type", text="draft")
            agent.key("ctrl+a")
            agent.send("type", text=line)
            if agent.random.random() < 0.5:
                agent.key("enter")
            else:
                agent.send("click", x=self.add["x"], y=self.add["y"])
            self.notes.insert(0, line)
            agent.until("verify", lambda: line in self.shown() and f"{len(self.notes)} note" in " ".join(self.shown()))
        else:
            agent.send("click", x=self.theme["x"], y=self.theme["y"])
            self.dark = not self.dark
            agent.until("theme", lambda: ask(agent.name, op="elements", find="Dark")["elements"][0]["checked"] == self.dark)


class Cross:
    def __init__(self, agent):
        self.agent = agent
        self.web = Chromium(agent, 900, 40, 940, 860)
        self.pad = Notepad(agent, 20, 60, 840, 620)

    def step(self):
        agent = self.agent
        self.pad.focus()
        line = agent.sentence()
        agent.key("ctrl+end")
        agent.send("type", text="\n" + line)
        self.pad.lines.append(line)
        self.pad.check()
        agent.key("shift+home")
        agent.copied(line)
        self.web.focus()
        agent.key("ctrl+end")
        agent.key("ctrl+v")
        self.web.value += line
        self.web.check()
        for app in agent.random.sample([self.pad, self.web], 2):
            app.focus()
            app.step()


KINDS = {"notepad": Notepad, "chromium": Chromium, "charmap": Charmap, "notes": Notes, "cross": Cross}


def worker(name, kind, start, seconds, seed, out, frames="1"):
    out = pathlib.Path(out)
    agent = Agent(name, int(seed), out)
    app = failure = None
    try:
        app = KINDS[kind](agent)
        agent.ready = time.time()
        while time.time() < float(start):
            time.sleep(0.001)
        end, picture = float(start) + float(seconds), 0
        while time.time() < end:
            app.step()
            if float(frames) and time.time() - picture >= float(frames):
                picture = time.time()
                agent.picture()
    except Exception as error:
        failure = f"{type(error).__name__}: {error}"
    (out / f"{name}.json").write_text(json.dumps({"name": name, "kind": kind, "shim": ask(name, op="info"), "start": float(start), "ready": getattr(agent, "ready", None), "failure": failure, "pids": sorted(agent.pids), "ops": agent.log}))


def operator(seconds, out):
    user = C.WinDLL("user32")
    V = C.c_void_p
    for call, result, args in (("GetForegroundWindow", V, []), ("GetWindowThreadProcessId", W.DWORD, [V, V]), ("CreateWindowExW", V, [W.DWORD, W.LPCWSTR, W.LPCWSTR, W.DWORD, C.c_int, C.c_int, C.c_int, C.c_int, V, V, V, V]), ("ShowWindow", W.BOOL, [V, C.c_int]), ("GetClassNameW", C.c_int, [V, W.LPWSTR, C.c_int]), ("IsWindowVisible", W.BOOL, [V]), ("GetWindowTextW", C.c_int, [V, W.LPWSTR, C.c_int]), ("SetWinEventHook", V, [W.DWORD, W.DWORD, V, V, W.DWORD, W.DWORD, W.DWORD]), ("GetGUIThreadInfo", W.BOOL, [W.DWORD, V])):
        getattr(user, call).restype, getattr(user, call).argtypes = result, args
    user.SetProcessDPIAware()

    class Input(C.Structure):
        _fields_ = [("size", W.UINT), ("time", W.DWORD)]

    class Focus(C.Structure):
        _fields_ = [("size", W.DWORD), ("flags", W.DWORD), ("active", V), ("focus", V), ("rest", V * 4), ("area", W.RECT)]

    def owner(window):
        pid = W.DWORD()
        user.GetWindowThreadProcessId(window, C.byref(pid))
        return pid.value

    def kind(window):
        text = C.create_unicode_buffer(128)
        user.GetClassNameW(window, text, 128)
        return text.value

    every = C.WINFUNCTYPE(W.BOOL, V, C.c_ssize_t)

    def visible():
        found = []
        user.EnumWindows(every(lambda window, _: (found.append(window), True)[1]), 0)
        return {window for window in found if user.IsWindowVisible(window)}

    report = {"samples": 0, "cursor_moves": 0, "cursor_moves_without_human_input": 0, "human_inputs": 0, "foreground_changes": [], "foreground_events": [], "focus_changes": 0, "clipboard_changes": 0, "new_windows": [], "fixture_input_messages": 0, "largest_gap_ms": 0}
    hook_type = C.WINFUNCTYPE(None, V, W.DWORD, V, C.c_long, C.c_long, W.DWORD, W.DWORD)
    hook = hook_type(lambda _, event, window, *rest: report["foreground_events"].append([time.time(), kind(window), owner(window)]))
    user.SetWinEventHook(3, 3, None, hook, 0, 0, 0)
    fixture = user.CreateWindowExW(0x08000080, "EDIT", "operator text", 0x00C00004, -420, 40, 380, 120, None, None, None, None)
    user.ShowWindow(fixture, 4)
    known, point, idle, focus, message, last = visible(), W.POINT(), Input(8, 0), Focus(), W.MSG(), None
    end, before = time.time() + float(seconds), time.perf_counter()
    while time.time() < end:
        while user.PeekMessageW(C.byref(message), None, 0, 0, 1):
            if 0x100 <= message.message <= 0x109 or 0x201 <= message.message <= 0x20E:
                report["fixture_input_messages"] += 1
            user.TranslateMessage(C.byref(message))
            user.DispatchMessageW(C.byref(message))
        user.GetCursorPos(C.byref(point))
        user.GetLastInputInfo(C.byref(idle))
        focus.size = C.sizeof(focus)
        user.GetGUIThreadInfo(0, C.byref(focus))
        now = ((point.x, point.y), user.GetForegroundWindow(), focus.focus, user.GetClipboardSequenceNumber(), idle.time)
        if last:
            human = now[4] != last[4]
            report["human_inputs"] += human
            report["cursor_moves"] += now[0] != last[0]
            report["cursor_moves_without_human_input"] += now[0] != last[0] and not human
            if now[1] != last[1]:
                report["foreground_changes"].append([time.time(), kind(now[1]), owner(now[1])])
            report["focus_changes"] += now[2] != last[2]
            report["clipboard_changes"] += now[3] != last[3]
            if not human and (now[0] != last[0] or now[1] != last[1] or now[3] != last[3]):
                pathlib.Path(out, "alarm").write_text(json.dumps([last, now]))
        last = now
        report["samples"] += 1
        if report["samples"] % 20 == 0:
            for window in visible() - known:
                known.add(window)
                report["new_windows"].append([kind(window), owner(window)])
        clock = time.perf_counter()
        report["largest_gap_ms"] = max(report["largest_gap_ms"], round((clock - before) * 1000, 1))
        before = clock
        time.sleep(0.002)
    text = C.create_unicode_buffer(128)
    user.GetWindowTextW(fixture, text, 128)
    report["fixture_text_intact"] = text.value == "operator text"
    pathlib.Path(out, "operator.json").write_text(json.dumps(report))


def memory():
    class Status(C.Structure):
        _fields_ = [("size", W.DWORD), ("load", W.DWORD), *[(name, C.c_ulonglong) for name in ("total", "free", "a", "b", "c", "d", "e")]]
    status = Status()
    status.size = C.sizeof(status)
    C.windll.kernel32.GlobalMemoryStatusEx(C.byref(status))
    return status.free // 2**20


def overlap(first, second):
    spans = [(op["t"], op["t"] + op["ms"] / 1000) for op in second]
    return sum(any(begin < op["t"] + op["ms"] / 1000 and op["t"] < end for begin, end in spans) for op in first)


def summary(out, names):
    operator = json.loads((out / "operator.json").read_text())
    results = {name: json.loads((out / f"{name}.json").read_text()) for name in names if (out / f"{name}.json").exists()}
    pids = {pid for result in results.values() for pid in result["pids"]}
    text = {"missing_workers": [name for name in names if name not in results], "agents": {}, "operator": {**{key: value for key, value in operator.items() if key not in ("foreground_changes", "foreground_events", "new_windows")},
        "foreground_changes": len(operator["foreground_changes"]), "foreground_events": len(operator["foreground_events"]),
        "agent_took_foreground": sum(entry[2] in pids for entry in operator["foreground_changes"] + operator["foreground_events"]),
        "agent_windows_on_operator_desktop": sum(entry[1] in pids for entry in operator["new_windows"])}}
    for name, result in results.items():
        ops = [op for op in result["ops"] if op["t"] >= result["start"]]
        others = [op for other, rest in results.items() if other != name for op in rest["ops"] if op["t"] >= rest["start"]]
        kinds = {}
        for op in ops:
            kinds.setdefault(op["op"], []).append(op)
        rows = {}
        for kind, group in sorted(kinds.items()):
            times = sorted(op["ms"] for op in group)
            rows[kind] = {"count": len(group), "failed": sum(not op["ok"] for op in group), "p50_ms": times[len(times) // 2], "p95_ms": times[int(len(times) * 0.95)]}
        text["agents"][name] = {"kind": result["kind"], "shims": result["shim"]["shims"], "unshimmed": result["shim"]["unshimmed_children"], "failure": result["failure"], "operations": len(ops), "failed": sum(not op["ok"] for op in ops), "seconds": round(ops[-1]["t"] - ops[0]["t"], 1) if ops else 0, "overlapping_another_agent": overlap(ops, others), "notes": [op["note"] for op in ops if op.get("note")][:3], "by_operation": rows}
    return text


def browser():
    playwright = glob.glob(os.environ["LOCALAPPDATA"] + r"\ms-playwright\chromium-*\chrome-win*\chrome.exe")
    places = [(base, path) for base in ("ProgramFiles", "ProgramFiles(x86)") for path in (r"Google\Chrome\Application\chrome.exe", r"Microsoft\Edge\Application\msedge.exe")]
    installed = [os.path.join(os.environ[base], path) for base, path in places if base in os.environ]
    return next(path for path in playwright + installed if os.path.exists(path))


def prepare(out):
    shutil.rmtree(out, ignore_errors=True)
    (out / "notepad").mkdir(parents=True)
    system = pathlib.Path(os.environ["WINDIR"], "System32")
    shutil.copy(system / "notepad.exe", out / "notepad")
    for language in system.glob("??-??/notepad.exe.mui"):
        (out / "notepad" / language.parent.name).mkdir()
        shutil.copy(language, out / "notepad" / language.parent.name)
    (out / "notes").mkdir()
    subprocess.run(["cmd", "/d", "/c", str(HERE.parent / "examples" / "notes" / "build.cmd"), str(out / "notes" / "Notes.exe")], check=True, capture_output=True)


def batch(out, seconds, frames, plan, lead=14):
    out = pathlib.Path(out).resolve()
    prepare(out)
    names = [name for name, _ in plan]
    free = memory()
    if free < 700:
        raise SystemExit(f"only {free} MB of memory is free")
    watch = subprocess.Popen([sys.executable, __file__, "operator", str(seconds + lead + 4), str(out)])
    created = {}
    workers = []
    lowest, aborted, after = free, None, free
    try:
        for name, _ in plan:
            created[name] = tool("create", name)
        start = time.time() + lead
        for index, (name, kind) in enumerate(plan):
            workers.append(subprocess.Popen([sys.executable, __file__, "worker", name, kind, str(start), str(seconds), str(1000 + index), str(out), str(frames)]))
        while any(process.poll() is None for process in workers):
            lowest = min(lowest, memory())
            alarm = (out / "alarm").exists()
            if alarm or lowest < 350 or time.time() > start + seconds + 40:
                aborted = "operator affected" if alarm else "memory" if lowest < 350 else "time"
                break
            time.sleep(0.1)
    finally:
        for process in workers:
            process.kill() if process.poll() is None else None
        ended = {}
        for name in names:
            clock = time.perf_counter()
            try:
                ended[name] = {**tool("destroy", name)["stopped"], "destroy_ms": round((time.perf_counter() - clock) * 1000)}
            except RuntimeError as error:
                ended[name] = {"error": str(error)}
    watch.wait()
    time.sleep(1)
    result = {"seconds": seconds, "aborted": aborted, "free_mb": {"before": free, "lowest": lowest, "after": memory()}, "ready_ms": {name: round(info["ready_ms"], 1) for name, info in created.items()}, "cleanup": ended, **summary(out, names)}
    (out / "summary.json").write_text(json.dumps(result, indent=1))
    return result


if __name__ == "__main__":
    verb, *rest = sys.argv[1:]
    if verb == "worker":
        worker(*rest)
    elif verb == "operator":
        operator(*rest)
    elif verb == "batch":
        result = batch(rest[0], float(rest[1]), rest[2], [tuple(item.split("=")) for item in rest[3:]])
        for name, agent in result["agents"].items():
            print("ok  " if agent["operations"] and not agent["failed"] and not agent["failure"] else "FAIL", name, agent["operations"], "actions", agent["failed"], "failed", agent["failure"] or "", agent["notes"][:2] or "")
        quiet = not result["aborted"] and not any(result["operator"][key] for key in ("cursor_moves_without_human_input", "clipboard_changes", "agent_took_foreground", "agent_windows_on_operator_desktop"))
        print("ok  " if quiet else "FAIL", "operator untouched", result["aborted"] or "")
        good = all(agent["operations"] and not agent["failed"] and not agent["failure"] for agent in result["agents"].values())
        raise SystemExit(not (good and quiet and not result["missing_workers"]))
