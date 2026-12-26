import ctypes as C, ctypes.wintypes as W, json, pathlib, sys, threading, time

from client import ask, tool

out = pathlib.Path(__file__).resolve().parent.parent / "results"
out.mkdir(exist_ok=True)
user = C.WinDLL("user32", use_last_error=True)
user.GetForegroundWindow.restype = C.c_void_p
rounds, names = int(sys.argv[1]) if len(sys.argv) > 1 else 40, ["twin-a", "twin-b"]
operator = {"holds": [bool(user.RegisterHotKey(None, one, 7, key)) for one, key in ((1, 0x86), (2, 0x85))], "hotkeys_received": 0, "cursor": 0, "foreground": 0, "clipboard": 0, "keys": 0}
stop, problems, timing = threading.Event(), [], {}


def look():
    point = W.POINT()
    user.GetCursorPos(C.byref(point))
    return (point.x, point.y), user.GetForegroundWindow(), user.GetClipboardSequenceNumber()


def drive(name, index):
    file = out / f"{name}.json"
    file.unlink(missing_ok=True)
    try:
        tool("launch", name, "--", sys.executable, pathlib.Path(__file__).with_name("fixture.py"), name, file, 0xA0 + index)
        gate.wait()
        began = time.perf_counter()
        for turn in range(rounds):
            ask(name, op="key", chord="ctrl+alt+shift+f23")
            ask(name, op="key", chord="ctrl+alt+shift+f22" if turn % 2 else "f24")
            time.sleep(0.12)
        timing[name] = round(time.perf_counter() - began, 2)
        time.sleep(1)
    except Exception as error:
        problems.append(f"{name}: {error}")
        gate.abort()


gate = threading.Barrier(2)
for name in names:
    tool("create", name)
threads = [threading.Thread(target=drive, args=pair) for pair in zip(names, (0, 1))]
[thread.start() for thread in threads]
last, message = look(), W.MSG()
while any(thread.is_alive() for thread in threads):
    while user.PeekMessageW(C.byref(message), None, 0, 0, 1):
        operator["hotkeys_received"] += message.message == 0x312
    now = look()
    for key, before, after in zip(("cursor", "foreground", "clipboard"), last, now):
        operator[key] += before != after
    operator["keys"] += any(user.GetAsyncKeyState(key) & 0x8000 for key in (0x86, 0x85, 0x87, 0x11, 0x12, 0x56))
    last = now
    if operator["clipboard"] or operator["cursor"]:
        problems.append("the operator was affected")
        break
    time.sleep(0.003)
result = {"rounds": rounds, "operator": operator, "seconds": timing, "agents": {}}
for name in names:
    try:
        seen = json.loads((out / f"{name}.json").read_text())
        paste, wanted = 0, ""
        for turn in range(rounds):
            wanted += f"{name}:{turn + 1} "
            if turn % 2:
                paste += 1
                wanted += f"<{name}={paste}>"
        seen["exact"] = seen["text"] == wanted
        seen["text"] = seen["text"][:120] if seen["exact"] else {"got": seen["text"][:400], "wanted": wanted[:200]}
        result["agents"][name] = {**seen, "info": tool("info", name), "clipboard": ask(name, op="clipboard")}
    except Exception as error:
        problems.append(f"{name}: {error}")
    ask(name, op="screenshot", file=str(out / f"{name}.png"))
result["ended"] = [tool("destroy", name)["stopped"]["processes_left"] for name in names]
result["problems"] = problems
(out / "twins.json").write_text(json.dumps(result, indent=1))
print(json.dumps(result, indent=1))
touched = any(operator[key] for key in ("hotkeys_received", "cursor", "foreground", "clipboard", "keys"))
raise SystemExit(bool(problems) or touched or not all(agent["exact"] for agent in result["agents"].values()))
