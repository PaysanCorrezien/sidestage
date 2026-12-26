import ctypes as C, ctypes.wintypes as W, json, pathlib, subprocess, sys, threading, time

import acceptance
from client import ask, tool

user, kernel = C.WinDLL("user32"), C.WinDLL("kernel32")
user.GetForegroundWindow.restype = C.c_void_p
kernel.GetTickCount.restype = W.DWORD
seconds, load = float(sys.argv[1]), int(sys.argv[2])


class Input(C.Structure):
    _fields_ = [("size", W.UINT), ("time", W.DWORD)]


trace, over = [], threading.Event()


def watch():
    idle = Input(8, 0)
    before = None
    while not over.is_set():
        user.GetLastInputInfo(C.byref(idle))
        now = (any(user.GetAsyncKeyState(button) & 0x8000 for button in (1, 2, 4)), user.GetForegroundWindow(), idle.time)
        if now != before:
            trace.append((time.time(), now[0], now[1] != (before or now)[1]))
        before = now
        time.sleep(0.002)


def near(begin, end):
    seen = [entry for entry in trace if begin <= entry[0] <= end]
    return {"inputs": len(seen), "button_down": any(entry[1] for entry in seen), "app_switch": any(entry[2] for entry in seen)}


out = pathlib.Path("results/menus").resolve()
acceptance.prepare(out)
threading.Thread(target=watch, daemon=True).start()
burn = [subprocess.Popen([sys.executable, "-c", "while True: pass"], creationflags=0x4000) for _ in range(load)]
tool("create", "menus")
result = {way: {"quiet": [0, 0], "you_active": [0, 0]} for way in ("click", "alt")}
failures = []
try:
    agent = acceptance.Agent("menus", 1, out)
    app = acceptance.Notepad(agent)
    bar = agent.element("Fichier", "File")
    menu = lambda: any(window["class"] == "#32768" for window in agent.windows())
    ask("menus", op="key", chord="alt")
    ask("menus", op="key", chord="right")
    ask("menus", op="key", chord="down")
    walked = [one["name"] for one in ask("menus", op="elements", hwnd=next(window["hwnd"] for window in agent.windows() if window["class"] == "#32768"))["elements"]]
    print("alt, right, down opens", walked[:3])
    for _ in range(2):
        ask("menus", op="key", chord="escape")
    end, turn = time.time() + seconds, 0
    while time.time() < end:
        turn += 1
        way = "click" if turn % 2 else "alt"
        began = time.time()
        said = None
        try:
            ask("menus", op="click", x=bar["x"], y=bar["y"]) if way == "click" else ask("menus", op="key", chord="alt+f")
        except RuntimeError as error:
            said = str(error)
        opened = agent.until("menu", menu, 0.6)
        around = near(began - 0.05, began + 0.15)
        row = result[way]["you_active" if around["inputs"] else "quiet"]
        row[0] += 1
        if not opened:
            row[1] += 1
            failures.append({"way": way, "took_ms": round((time.time() - began) * 1000), "said": said, "windows": [one["class"] for one in agent.windows()], **around})
        for _ in range(2):
            ask("menus", op="key", chord="escape")
        agent.until("closed", lambda: not menu(), 0.6)
finally:
    over.set()
    [one.kill() for one in burn]
    print("retries", tool("info", "menus")["menu_retries"])
    tool("destroy", "menus")
print(json.dumps({"tries_and_failures": result, "failures": failures[:12]}, indent=1))
raise SystemExit(bool(failures))
