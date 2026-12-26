import ctypes as C, ctypes.wintypes as W, json, pathlib, subprocess, sys, time

from acceptance import memory, prepare
from client import ask, tool

here = pathlib.Path(__file__).resolve().parent
out = here.parent / "results" / "live"
stop = here.parent / "results" / "stop-live"
minutes, plan = float(sys.argv[1]), [item.split("=") for item in sys.argv[2:]]
V = C.c_void_p
user, kernel = C.WinDLL("user32"), C.WinDLL("kernel32")
kernel.GetTickCount.restype = W.DWORD
for call, result, args in (("GetForegroundWindow", V, []), ("GetWindowThreadProcessId", W.DWORD, [V, V]), ("IsWindowVisible", W.BOOL, [V]), ("GetClipboardOwner", V, []), ("GetClassNameW", C.c_int, [V, W.LPWSTR, C.c_int])):
    getattr(user, call).restype, getattr(user, call).argtypes = result, args
every = C.WINFUNCTYPE(W.BOOL, V, C.c_ssize_t)


class Input(C.Structure):
    _fields_ = [("size", W.UINT), ("time", W.DWORD)]


def owner(window):
    pid = W.DWORD()
    user.GetWindowThreadProcessId(window, C.byref(pid))
    return pid.value


def visible():
    found = []
    user.EnumWindows(every(lambda window, _: (found.append(window), True)[1]), 0)
    return {window for window in found if user.IsWindowVisible(window)}


def agents():
    listed = subprocess.run(["powershell", "-NoProfile", "-Command", "Get-CimInstance Win32_Process | ForEach-Object { \"$($_.ProcessId) $($_.ParentProcessId) $($_.Name)\" }"], capture_output=True, text=True).stdout.split("\n")
    rows = [line.split(" ", 2) for line in listed if line.count(" ") >= 2]
    known = {tool("info", name)["pid"] for name, _ in plan}
    grown = True
    while grown:
        more = {int(pid) for pid, parent, _ in rows if int(parent) in known} - known
        grown = bool(more)
        known |= more
    return known


stop.unlink(missing_ok=True)
prepare(out)
workers, report = [], {"agents_took_foreground": 0, "agent_windows_on_your_desktop": 0, "agent_owned_your_clipboard": 0, "cursor_moves_without_input": 0, "your_inputs": 0, "your_foreground_changes": 0, "your_clipboard_changes": 0, "samples": 0, "events": [], "menu_retries": {}, "busy_seconds": 0}
busy, switches, presses, failures_near = set(), [], [], []
try:
    for name, _ in plan:
        tool("create", name)
    start = time.time() + 14
    for index, (name, kind) in enumerate(plan):
        workers.append(subprocess.Popen([sys.executable, str(here / "acceptance.py"), "worker", name, kind, str(start), str(minutes * 60), str(900 + index), str(out), "5"], creationflags=0x08000000))
    time.sleep(12)
    ours, looked, known = agents(), time.time(), visible()
    point, idle, last = W.POINT(), Input(8, 0), None
    print("running", flush=True)
    while any(worker.poll() is None for worker in workers) and not stop.exists():
        user.GetCursorPos(C.byref(point))
        user.GetLastInputInfo(C.byref(idle))
        now = ((point.x, point.y), user.GetForegroundWindow(), user.GetClipboardSequenceNumber(), idle.time)
        if last:
            human = now[3] != last[3]
            report["your_inputs"] += human
            if human:
                busy.add(int(time.time()))
            if any(user.GetAsyncKeyState(button) & 0x8000 for button in (1, 2, 4)) and (not presses or time.time() - presses[-1] > 0.05):
                presses.append(time.time())
            report["cursor_moves_without_input"] += now[0] != last[0] and (kernel.GetTickCount() - idle.time) & 0xFFFFFFFF > 100
            if now[1] != last[1]:
                report["your_foreground_changes"] += 1
                switches.append(time.time())
                if now[1] and owner(now[1]) in ours:
                    report["agents_took_foreground"] += 1
                    report["events"].append([time.time(), "foreground"])
            if now[2] != last[2]:
                report["your_clipboard_changes"] += 1
                if owner(user.GetClipboardOwner()) in ours:
                    report["agent_owned_your_clipboard"] += 1
                    report["events"].append([time.time(), "clipboard"])
        last = now
        report["samples"] += 1
        if report["samples"] % 25 == 0:
            for window in visible() - known:
                known.add(window)
                if owner(window) in ours:
                    report["agent_windows_on_your_desktop"] += 1
                    report["events"].append([time.time(), "window"])
        if time.time() - looked > 60:
            ours, looked = ours | agents(), time.time()
            for name, _ in plan:
                count = tool("info", name)["menu_retries"]
                if count != report["menu_retries"].get(name, 0):
                    report["menu_retries"][name] = count
                    report["events"].append([time.time(), f"menu retry in the last minute in {name}"])
            report["free_mb"] = memory()
            (out / "live.json").write_text(json.dumps(report, indent=1))
            if report["free_mb"] < 400:
                report["events"].append([time.time(), "stopped: memory is low"])
                break
        time.sleep(0.004)
finally:
    for worker in workers:
        try:
            worker.wait(1 if stop.exists() else 40)
        except subprocess.TimeoutExpired:
            worker.kill()
    report["cleanup"] = [tool("destroy", name) for name, _ in plan]
    report["agents"] = {}
    for name, _ in plan:
        file = out / f"{name}.json"
        if file.exists():
            seen = json.loads(file.read_text())
            for op in seen["ops"]:
                if not op["ok"]:
                    close = lambda times: any(op["t"] - 0.3 < one < op["t"] + 0.3 for one in times)
                    failures_near.append({"agent": name, "op": op["op"], "t": op["t"], "you_active": int(op["t"]) in busy, "button_down": close(presses), "app_switch": close(switches)})
            report["agents"][name] = {"operations": len(seen["ops"]), "failed": sum(not op["ok"] for op in seen["ops"]), "failure": seen["failure"], "notes": [op["note"] for op in seen["ops"] if op.get("note")][:5]}
    report["busy_seconds"], report["failures_near"] = len(busy), failures_near
    (out / "live.json").write_text(json.dumps(report, indent=1))
    print(json.dumps(report, indent=1), flush=True)
