import ctypes as C, json, os, pathlib, subprocess, sys, threading, time

from client import TOOL, ask, tool

here = pathlib.Path(__file__).resolve().parent
out = here.parent / "results" / "stress"
out.mkdir(parents=True, exist_ok=True)
FIXTURE = str(here / "fixture.py")
kernel = C.WinDLL("kernel32")


def read(file, test=lambda seen: True, seconds=8):
    until = time.time() + seconds
    seen = None
    while time.time() < until:
        try:
            seen = json.loads(file.read_text())
            if test(seen):
                return seen
        except (OSError, ValueError):
            pass
        time.sleep(0.05)
    raise RuntimeError(f"not reached: {json.dumps(seen)[:300]}")


def fixture(name, label, *prefix, flags=()):
    file = out / f"{label}.json"
    file.unlink(missing_ok=True)
    started = tool("launch", name, *flags, "--", *prefix, sys.executable, FIXTURE, label, file, 7)
    read(file)
    return file, started


def child(name):
    file, _ = fixture(name, "child", "cmd.exe", "/c")
    ask(name, op="key", chord="ctrl+alt+shift+f22")
    seen = read(file, lambda seen: "<child=1>" in seen.get("text", ""))
    return {"registered": seen["registered"], "text": seen["text"], "shims": tool("info", name)["shims"]}


def crash(name):
    file, started = fixture(name, "crash")
    script = "import ctypes,os;u=ctypes.windll.user32;print(u.OpenClipboard(None));os._exit(3)"
    tool("launch", name, "--no-wait", "--", sys.executable, "-c", script)
    time.sleep(1)
    ask(name, op="key", chord="ctrl+alt+shift+f22")
    after_lock = read(file, lambda seen: "<crash=1>" in seen.get("text", ""))["text"]
    subprocess.run(["taskkill", "/f", "/pid", str(started["pid"])], capture_output=True)
    time.sleep(0.5)
    file, _ = fixture(name, "again")
    ask(name, op="key", chord="ctrl+alt+shift+f23")
    seen = read(file, lambda seen: "again:1" in seen.get("text", ""))
    return {"clipboard_freed": after_lock, "hotkeys_freed": seen["registered"], "text": seen["text"]}


def rivals(name):
    fixture(name, "rival-1")
    file, _ = fixture(name, "rival-2")
    return {"second_app_same_shortcut": read(file)["registered"]}


def mouse(name):
    file, started = fixture(name, "mouse")
    ask(name, op="type", text="one two three")
    window = started["window"]
    script = f"""
import ctypes,time
u=ctypes.windll.user32
u.SetCursorPos({window['x'] + 40},{window['y'] + 40})
p=ctypes.wintypes.POINT() if hasattr(ctypes,'wintypes') else (ctypes.c_long*2)()
u.GetCursorPos(ctypes.byref(p))
u.mouse_event(2,0,0,0,0);u.mouse_event(1,200,0,0,0);u.mouse_event(4,0,0,0,0)
time.sleep(.5)
open(r'{out}\\cursor.txt','w').write(str(list(p)))
"""
    tool("launch", name, "--no-wait", "--", sys.executable, "-c", script)
    time.sleep(1.2)
    selected = ask(name, op="copy")["text"]
    return {"cursor": (out / "cursor.txt").read_text(), "selected_by_drag": selected}


def bits(name):
    small = r"C:\Windows\SysWOW64\charmap.exe"
    try:
        tool("launch", name, "--", small)
        refused = None
    except RuntimeError as error:
        refused = str(error)
    plain = tool("launch", name, "--plain", "--", small)["window"]["class"]
    return {"refused": refused, "plain": plain}


def originals(name):
    file = out / "originals.txt"
    file.unlink(missing_ok=True)
    script = f"""
import ctypes as C,subprocess
u=C.windll.user32;P=C.WINFUNCTYPE(C.c_ssize_t,C.c_int,C.c_size_t,C.c_ssize_t);keep=P(lambda a,b,c:0);r=[]
for name in ('SetWindowsHookExW','SetWindowsHookExA'):
    make=getattr(u,name);make.restype=C.c_void_p
    for kind,thread in ((3,C.windll.kernel32.GetCurrentThreadId()),(13,0)):
        hook=make(kind,keep,None,thread);r+=[bool(hook),bool(u.UnhookWindowsHookEx(C.c_void_p(hook)))]
r.append(not u.UnhookWindowsHookEx(C.c_void_p(4660)))
b=(C.c_byte*72)();b[0]=72;r.append(bool(u.GetGUIThreadInfo(C.windll.kernel32.GetCurrentThreadId(),b)))
r.append(subprocess.run(['cmd','/c','exit 5']).returncode==5)
open(r'{file}','w').write(str(all(r))+str(r))
"""
    tool("launch", name, "--no-wait", "--", sys.executable, "-c", script)
    until = time.time() + 6
    while not file.exists() and time.time() < until:
        time.sleep(0.05)
    time.sleep(0.1)
    return {"all_work": file.read_text() if file.exists() else "the app died"}


def killed(name):
    file, started = fixture(name, "killed")
    subprocess.run(["taskkill", "/f", "/pid", str(tool("info", name)["pid"])], capture_output=True)
    time.sleep(0.7)
    handle = kernel.OpenProcess(0x100000, False, started["pid"])
    gone = not handle or kernel.WaitForSingleObject(handle, 0) == 0
    tool("destroy", name)
    tool("create", name)
    return {"apps_ended_with_host": gone, "restarted_windows": len(ask(name, op="windows")["windows"])}


def cost(name):
    result = {}
    for flags, label in (((), "shim"), (("--plain",), "plain")):
        times = []
        for _ in range(8):
            clock = time.perf_counter()
            tool("launch", name, *flags, "--no-wait", "--", "cmd.exe", "/c", "exit")
            times.append((time.perf_counter() - clock) * 1000)
        result[f"launch_{label}_ms"] = round(sorted(times)[4], 1)
        file = out / f"spawn-{label}.txt"
        file.unlink(missing_ok=True)
        script = f"import subprocess,time;t=time.perf_counter();[subprocess.run(['cmd','/c','exit']) for _ in range(20)];open(r'{file}','w').write(str((time.perf_counter()-t)*50))"
        tool("launch", name, *flags, "--no-wait", "--", sys.executable, "-c", script)
        until = time.time() + 15
        while not (file.exists() and file.read_text()) and time.time() < until:
            time.sleep(0.05)
        result[f"child_process_{label}_ms"] = round(float(file.read_text()), 1)
    return result


def code(name):
    app = pathlib.Path(os.environ["LOCALAPPDATA"], "Programs/Microsoft VS Code/Code.exe")
    note = out / "code.txt"
    note.write_text("")
    window = tool("launch", name, "--", app, r"--user-data-dir={profile}\code", r"--extensions-dir={profile}\extensions", "--new-window", "--skip-welcome", "--skip-release-notes", "--disable-workspace-trust", "--disable-updates", "--disable-telemetry", note)["window"]
    time.sleep(8)
    ask(name, op="click", x=window["x"] + window["width"] // 2, y=window["y"] + window["height"] // 2)
    ask(name, op="type", text="copied line")
    for chord in ("ctrl+a", "ctrl+c", "end", "enter", "ctrl+v", "ctrl+s"):
        ask(name, op="key", chord=chord)
        time.sleep(0.25)
    until = time.time() + 5
    while not note.read_text() and time.time() < until:
        time.sleep(0.1)
    ask(name, op="screenshot", file=str(out / "code.png"))
    return {"saved": note.read_text(), "clipboard": ask(name, op="clipboard")["text"]}


def edge(name):
    page = out / "edge.html"
    page.write_text("<title>none</title><textarea autofocus id=t style='width:90%;height:300px' oninput='document.title=t.value'></textarea>")
    window = tool("launch", name, "--", r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe", r"--user-data-dir={profile}\edge", "--no-first-run", "--window-position=20,20", "--window-size=900,700", "--app=" + page.as_uri())["window"]
    time.sleep(4)
    ask(name, op="click", x=window["x"] + 300, y=window["y"] + 200)
    ask(name, op="type", text="edge ")
    for chord in ("ctrl+a", "ctrl+c", "end", "ctrl+v"):
        ask(name, op="key", chord=chord)
    time.sleep(0.6)
    return {"title": next((one["title"] for one in ask(name, op="windows")["windows"] if one["hwnd"] == window["hwnd"]), None)}


GOOD = {
    "child": lambda seen: seen["registered"] == [True, True] and seen["text"] == "<child=1>",
    "crash": lambda seen: seen["clipboard_freed"] == "<crash=1>" and seen["hotkeys_freed"] == [True, True] and seen["text"] == "again:1 ",
    "rivals": lambda seen: seen["second_app_same_shortcut"] == [False, False],
    "mouse": lambda seen: seen["cursor"] == "[120, 120]" and seen["selected_by_drag"] != "",
    "bits": lambda seen: "64-bit" in seen["refused"] and seen["plain"],
    "killed": lambda seen: seen["apps_ended_with_host"] and seen["restarted_windows"] == 0,
    "originals": lambda seen: seen["all_work"].startswith("True"),
    "code": lambda seen: seen["saved"] == "copied line\ncopied line" and seen["clipboard"] == "copied line",
    "edge": lambda seen: (seen["title"] or "").startswith("edge edge"),
    "cost": lambda seen: seen["child_process_shim_ms"] < 80,
}

if __name__ == "__main__":
    results = {}

    def one(test):
        name = "stress-" + test.__name__
        try:
            tool("create", name)
            results[test.__name__] = test(name)
        except Exception as error:
            results[test.__name__] = {"error": f"{type(error).__name__}: {error}"}
        finally:
            try:
                results[test.__name__]["left"] = tool("destroy", name)["stopped"].get("processes_left")
            except RuntimeError as error:
                results[test.__name__]["cleanup"] = str(error)

    chosen = [globals()[name] for name in sys.argv[1:]]
    threads = [threading.Thread(target=one, args=(test,)) for test in chosen]
    [thread.start() for thread in threads]
    [thread.join() for thread in threads]
    for name, result in results.items():
        result["passed"] = "error" not in result and "cleanup" not in result and bool(GOOD[name](result))
        print("ok  " if result["passed"] else "FAIL", name, json.dumps(result, ensure_ascii=False))
    (out / f"{'-'.join(sys.argv[1:])}.json").write_text(json.dumps(results, indent=1))
    raise SystemExit(not all(result["passed"] for result in results.values()))
