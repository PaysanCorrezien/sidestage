import ctypes, json, os, pathlib, subprocess, sys, threading, time

from client import TOOL, ask, tool

out = pathlib.Path(__file__).resolve().parent.parent / "results" / "faults"
out.mkdir(parents=True, exist_ok=True)
HEAD = """
import ctypes as C,os,subprocess,sys,time
u=C.WinDLL('user32',use_last_error=True);k=C.WinDLL('kernel32',use_last_error=True)
V=C.c_void_p
k.GlobalAlloc.restype=k.GlobalLock.restype=u.SetClipboardData.restype=u.GetClipboardData.restype=u.SetWindowsHookExW.restype=k.OpenMutexW.restype=V
k.GlobalAlloc.argtypes=[C.c_uint,C.c_size_t];k.GlobalLock.argtypes=k.GlobalUnlock.argtypes=[V];u.SetClipboardData.argtypes=[C.c_uint,V]
u.UnhookWindowsHookEx.argtypes=[V]
def put(kind,data):
    m=k.GlobalAlloc(2,len(data));C.memmove(k.GlobalLock(m),data,len(data));k.GlobalUnlock(m);return bool(u.SetClipboardData(kind,m))
def copy(kind,data):
    u.OpenClipboard(None);u.EmptyClipboard();done=put(kind,data);u.CloseClipboard();return done
def private():
    class M(C.Structure):_fields_=[('a',C.c_uint),('b',C.c_uint)]+[(x,C.c_size_t) for x in 'cdefghijk']
    m=M();m.a=C.sizeof(m);C.windll.psapi.GetProcessMemoryInfo(V(-1),C.byref(m),m.a);return m.k>>20
"""


def script(name, label, code, seconds=20, flags=(), wait=True):
    file = out / f"{label}.txt"
    file.unlink(missing_ok=True)
    source = out / f"{label}.py"
    source.write_text(HEAD + code + f"\nopen(r'{file}.new','w').write(repr(r))\nos.replace(r'{file}.new',r'{file}')\n", encoding="utf-8")
    tool("launch", name, *flags, "--no-wait", "--", sys.executable, source)
    until = time.time() + seconds
    while wait and time.time() < until:
        if file.exists():
            return eval(file.read_text())
        time.sleep(0.03)
    return None if not wait else "no answer"


def escape(name):
    tries = script(name, "escape", r"""
def start(desk,line='cmd.exe /c exit 7'):
    s=subprocess.STARTUPINFO();b=(C.c_byte*104)();C.cast(b,C.POINTER(C.c_uint))[0]=104
    t=C.create_unicode_buffer(desk);C.cast(C.byref(b,16),C.POINTER(V))[0]=C.cast(t,V).value
    p=(C.c_byte*24)();ok=k.CreateProcessW(None,C.create_unicode_buffer(line),None,None,False,0x08000000,None,None,b,p);return bool(ok),C.get_last_error()
r=[start(d) for d in ('WinSta0\\Default','default','Winlogon','sidestage-other')]""")
    return {"passed": all(not one[0] for one in tries), "tries": tries, "refused": tool("info", name)["refused_children"]}


def small(name):
    code = r"""
try:r=subprocess.run([r'C:\Windows\SysWOW64\cmd.exe','/c','exit 77']).returncode
except OSError as e:r=e.winerror"""
    strict, loose = script(name, "small-strict", code), script(name, "small-loose", code, flags=("--loose",))
    return {"passed": strict == 5 and loose == 77, "strict": strict, "loose": loose}


def leak(name):
    grown = script(name, "leak", """
copy(13,b'a\\0'*500000+b'\\0\\0');a=private()
done=all([copy(13,b'a\\0'*500000+b'\\0\\0') for _ in range(400)])
r=(done,private()-a)""")
    return {"passed": grown[0] and grown[1] < 20, "copied": grown[0], "grown_mb": grown[1]}


def large(name):
    seen = script(name, "large", """
big=bytes(range(256))*4*30000
a=copy(8,big);u.OpenClipboard(None);h=u.GetClipboardData(8);same=C.string_at(k.GlobalLock(h),len(big))==big;u.CloseClipboard()
b=copy(8,b'x'*(70<<20));c=copy(13,'after'.encode('utf-16le')+b'\\0\\0');r=(a,same,b,c)""")
    return {"passed": seen == (True, True, False, True) and ask(name, op="clipboard")["text"] == "after", "seen": seen}


def accents(name):
    seen = script(name, "accents", """
copy(1,'d\\xe9j\\xe0 \\u20ac'.encode('mbcs')+b'\\0');u.OpenClipboard(None);a=C.wstring_at(k.GlobalLock(u.GetClipboardData(13)));u.CloseClipboard()
copy(13,'d\\xe9j\\xe0 \\u20ac'.encode('utf-16le')+b'\\0\\0');u.OpenClipboard(None);b=C.string_at(k.GlobalLock(u.GetClipboardData(1))).decode('mbcs');c=C.string_at(k.GlobalLock(u.GetClipboardData(7))).decode('oem')[:4];u.CloseClipboard()
r=(a,b,c)""")
    return {"passed": seen == ("déjà €", "déjà €", "déjà"), "seen": seen}


def rendering(name):
    seen = script(name, "rendering", """
P=C.WINFUNCTYPE(C.c_ssize_t,V,C.c_uint,C.c_size_t,C.c_ssize_t);asked=[]
u.CreateWindowExW.restype=u.SetWindowLongPtrW.restype=V;u.SetWindowLongPtrW.argtypes=[V,C.c_int,V];u.DefWindowProcW.argtypes=[V,C.c_uint,C.c_size_t,C.c_ssize_t];u.OpenClipboard.argtypes=[V]
def proc(h,m,w,l):
    if m==0x305:asked.append(w);put(w,'late'.encode('utf-16le')+b'\\0\\0');return 0
    return u.DefWindowProcW(h,m,w,l)
f=P(proc);h=u.CreateWindowExW(0,'STATIC',None,0,0,0,0,0,None,None,None,None);u.SetWindowLongPtrW(h,-4,C.cast(f,V))
u.OpenClipboard(h);u.EmptyClipboard();u.SetClipboardData(13,None);u.CloseClipboard();a=u.GetClipboardSequenceNumber()
u.OpenClipboard(None);text=C.wstring_at(k.GlobalLock(u.GetClipboardData(13)));u.CloseClipboard();b=u.GetClipboardSequenceNumber()
copy(13,'new'.encode('utf-16le')+b'\\0\\0');r=(text,asked,b==a,u.GetClipboardSequenceNumber()!=b)""")
    return {"passed": seen == ("late", [13], True, True), "seen": seen}


def locks(name):
    for kind in ("lock", "input"):
        script(name, f"hold-{kind}", f"""
m=k.OpenMutexW(0x1F0001,False,'Local\\\\sidestage-{name}-{kind}');r=k.WaitForSingleObject(V(m),1000)
open(r'{out}\\\\held-{kind}','w').write(str(r));time.sleep(1);os._exit(9)""", wait=False)
    time.sleep(3)
    clock = time.perf_counter()
    seen = script(name, "after", "r=(copy(13,'fine'.encode('utf-16le')+b'\\0\\0'),bool(u.RegisterHotKey(None,1,7,0x86)))")
    ask(name, op="info")
    held = [(out / f"held-{kind}").read_text() for kind in ("lock", "input")]
    return {"passed": seen == (True, True) and held == ["0", "0"], "seen": seen, "held": held, "ms": round((time.perf_counter() - clock) * 1000)}


def torn(name):
    script(name, "torn", """
data='b'.encode('utf-16le')*2000000+b'\\0\\0'
while True:copy(13,data)""", wait=False)
    results = []
    until = time.time() + 3
    while time.time() < until:
        text = ask(name, op="clipboard")["text"]
        results.append(text is None or text == "b" * 2000000)
    return {"passed": all(results), "reads": len(results)}


def stall(name):
    pipe = open(rf"\\.\pipe\sidestage-{name}", "r+b", buffering=0)
    clock = time.perf_counter()
    seen = []
    thread = threading.Thread(target=lambda: seen.append(tool("info", name)["running"]))
    thread.start()
    thread.join(20)
    waited = time.perf_counter() - clock
    pipe.close()
    return {"passed": seen == [True], "seconds": round(waited, 1)}


def race(name):
    problems = []

    def turn(index):
        for _ in range(6):
            try:
                tool("create" if index % 2 else "destroy", name + "-r")
            except RuntimeError as error:
                if "already running" not in str(error):
                    problems.append(str(error))

    threads = [threading.Thread(target=turn, args=(index,)) for index in range(6)]
    [one.start() for one in threads]
    [one.join() for one in threads]
    tool("destroy", name + "-r")
    tool("create", name + "-r")
    works = tool("info", name + "-r")["running"]
    tool("destroy", name + "-r")
    return {"passed": works and not problems, "problems": problems[:3]}


def leaving(name):
    note = out / "typed.json"
    note.unlink(missing_ok=True)
    fixture = pathlib.Path(__file__).with_name("fixture.py")
    tool("launch", name, "--", sys.executable, fixture, "leaving", note, 7)
    time.sleep(1)
    for turn in range(10):
        script(name, f"leaving-{turn % 2}", f"""
class K(C.Structure):_fields_=[('t',C.c_uint),('p',C.c_uint),('v',C.c_ushort),('s',C.c_ushort),('f',C.c_uint),('m',C.c_uint),('g',C.c_uint),('x',C.c_size_t),('z',C.c_byte*8)]
w='bye {turn} ';e=(K*(2*len(w)))()
for i,c in enumerate(w):
    for q in(0,1):e[2*i+q].t=1;e[2*i+q].s=ord(c);e[2*i+q].f=4|2*q
if {turn}%2:u.CreateWindowExW(0,'STATIC','x',0,0,0,9,9,None,None,None,None)
r=u.SendInput(len(e),e,40);open(r'{out}\\\\leaving-{turn % 2}.txt','w').write('1');os._exit(0)""")
        time.sleep(0.1)
    time.sleep(0.5)
    text = json.loads(note.read_text())["text"]
    return {"passed": text == "".join(f"bye {turn} " for turn in range(10)), "text": text}


def impostor(name):
    code = r"""
def go(path):
    try:return subprocess.run([path,'/c','exit 77 & rem --type=x']).returncode
    except OSError as e:return e.winerror
r=(go(r'C:\Windows\SysWOW64\cmd.exe'),go(r'C:\Windows\System32\cmd.exe'))"""
    script(name, "tolerant", "r=1;time.sleep(6)", flags=("--loose",), wait=False)
    time.sleep(0.5)
    seen = script(name, "impostor", code)
    info = tool("info", name)
    return {"passed": seen == (5, 77) and info["refused_children"] == 1 and info["unshimmed_children"] == 0, "seen": seen, "unshimmed": info["unshimmed_children"]}


def second_host(name):
    script(name, "keep", "r=copy(13,'kept'.encode('utf-16le')+b'\\0\\0')")
    late = subprocess.run([str(TOOL), "serve", name], capture_output=True, text=True, encoding="utf-8", timeout=20)
    return {"passed": late.returncode != 0 and ask(name, op="clipboard")["text"] == "kept", "said": late.stderr.strip()}


def frozen(name):
    script(name, "sleeper", "r=1;time.sleep(300)", wait=False)
    time.sleep(0.5)
    host = tool("info", name)["pid"]
    kernel, native = ctypes.WinDLL("kernel32"), ctypes.WinDLL("ntdll")
    kernel.OpenProcess.restype = ctypes.c_void_p
    handle = ctypes.c_void_p(kernel.OpenProcess(0x100800, False, host))
    native.NtSuspendProcess(handle)
    clock = time.perf_counter()
    said = tool("destroy", name)
    folder = pathlib.Path(os.environ["LOCALAPPDATA"], "Sidestage", name)
    return {"passed": kernel.WaitForSingleObject(handle, 0) == 0 and not folder.exists() and "forced" in said["stopped"], "seconds": round(time.perf_counter() - clock)}


def sweep(name):
    root = pathlib.Path(os.environ["LOCALAPPDATA"], "Sidestage")
    kernel = ctypes.WinDLL("kernel32")
    kernel.GetCurrentProcess.restype = ctypes.c_void_p
    times = (ctypes.c_uint64 * 4)()
    kernel.GetProcessTimes(ctypes.c_void_p(kernel.GetCurrentProcess()), *[ctypes.byref(times, 8 * index) for index in range(4)])
    keep = [root / "mcp-999999", root / f"mcp-{os.getpid()}-{times[0]:x}"]
    drop = [root / f"mcp-{os.getpid()}-1", root / "mcp-999996-1"]
    for folder in keep + drop:
        folder.mkdir()
        (folder / "note").write_text("x")
    subprocess.run([str(TOOL), "mcp"], input="", text=True, timeout=30)
    result = [folder.exists() for folder in keep + drop]
    for folder in keep:
        (folder / "note").unlink(missing_ok=True)
        folder.rmdir()
    try:
        tool("create", "mcp-1-1")
        named = True
    except RuntimeError:
        named = False
    return {"passed": result == [True, True, False, False] and not named, "left": result}


def stray(name):
    kernel, user = ctypes.WinDLL("kernel32"), ctypes.WinDLL("user32")
    kernel.CreateProcessW.argtypes = [ctypes.c_void_p, ctypes.c_wchar_p, *[ctypes.c_void_p] * 2, ctypes.c_int, ctypes.c_uint, *[ctypes.c_void_p] * 4]
    title = ctypes.create_unicode_buffer(f"WinSta0\\sidestage-{name}")

    def outside(desktop):
        info, made = (ctypes.c_uint64 * 13)(104, 0, ctypes.addressof(desktop)), (ctypes.c_uint64 * 3)()
        assert kernel.CreateProcessW(None, ctypes.create_unicode_buffer("charmap.exe"), None, None, 0, 0, None, None, ctypes.addressof(info), ctypes.addressof(made))
        return ctypes.c_void_p(made[0])

    app = outside(title)
    user.WaitForInputIdle(app, 5000)
    time.sleep(0.3)
    began = time.perf_counter()
    if name.endswith("orphan"):
        subprocess.run(["taskkill", "/f", "/pid", str(tool("info", name)["pid"])], capture_output=True)
    said = tool("destroy", name)
    gone = kernel.WaitForSingleObject(app, 0) == 0
    if not gone:
        kernel.TerminateProcess(app, 1)
    tool("create", name)
    return {"passed": gone and "leftover" not in said, "seconds": round(time.perf_counter() - began, 1)}


def orphan(name):
    return stray(name)


def leftover(name):
    folder = pathlib.Path(os.environ["LOCALAPPDATA"], "Sidestage", name)
    old = folder / "profile" / "old"
    old.write_text("x")
    kernel = ctypes.WinDLL("kernel32")
    kernel.CreateFileW.restype = ctypes.c_void_p
    handle = kernel.CreateFileW(str(old), 0x80000000, 0, None, 3, 0, None)
    said = tool("destroy", name)
    try:
        tool("create", name)
        reused = True
    except RuntimeError:
        reused = False
    kernel.CloseHandle(ctypes.c_void_p(handle))
    tool("create", name)
    return {"passed": "leftover" in said and not reused and not old.exists(), "reused": reused}


def visible_host(name):
    said = subprocess.run([str(TOOL), "serve", name + "-x"], capture_output=True, text=True, encoding="utf-8", timeout=10)
    return {"passed": said.returncode != 0 and "hidden desktop" in said.stderr, "said": said.stderr.strip()}


WINDOW = """
make=u.CreateWindowExW;make.restype=V;make.argtypes=[C.c_uint,C.c_wchar_p,C.c_wchar_p,C.c_uint]+[C.c_int]*4+[V]*4
def show(title,wide):make(0,'STATIC',title,0x10CF0000,40,40,wide,400,None,None,None,None)
def pump(seconds):
    m=C.create_string_buffer(64);end=time.time()+seconds
    while time.time()<end:
        while u.PeekMessageW(m,None,0,0,1):u.DispatchMessageW(m)
        time.sleep(.01)
"""


def hung(name):
    script(name, "hung", WINDOW + "show('stuck',600);pump(1);time.sleep(300);r=1", wait=False)
    time.sleep(8)
    clock = time.perf_counter()
    ask(name, op="screenshot", file=str(out / "hung.png"))
    shot = time.perf_counter() - clock
    ended = tool("destroy", name)["stopped"]
    return {"passed": shot < 12 and "forced" not in ended, "screenshot_seconds": round(shot, 1)}


def neighbour(name):
    script(name, "early", WINDOW + "time.sleep(1.5);show('early',1500);pump(20);r=1", wait=False)
    source = out / "late.py"
    source.write_text(HEAD + WINDOW + "time.sleep(3);show('late',300);pump(20)", encoding="utf-8")
    window = tool("launch", name, "--", sys.executable, source)["window"]
    return {"passed": window["title"] == "late", "got": window["title"]}


def dos_text(name):
    seen = script(name, "dos", """
copy(7,'d\\xe9j\\xe0'.encode('oem')+b'\\0');u.OpenClipboard(None);a=C.wstring_at(k.GlobalLock(u.GetClipboardData(13)));b=C.string_at(k.GlobalLock(u.GetClipboardData(1))).decode('mbcs');u.CloseClipboard()
copy(1,'d\\xe9j\\xe0'.encode('mbcs')+b'\\0');u.OpenClipboard(None);c=C.string_at(k.GlobalLock(u.GetClipboardData(7))).decode('oem');u.CloseClipboard()
late=put(13,b'z\\0\\0\\0');r=(a,b,c,late)""")
    return {"passed": seen == ("déjà", "déjà", "déjà", False), "seen": seen}


def shot(name):
    seen = script(name, "shot", """
g=C.WinDLL('gdi32');u.CreateWindowExW.restype=u.GetDC.restype=g.CreateCompatibleDC.restype=g.CreateCompatibleBitmap.restype=g.SelectObject.restype=V
u.CreateWindowExW.argtypes=[C.c_uint,C.c_wchar_p,C.c_wchar_p,C.c_uint]+[C.c_int]*4+[V]*4
g.CreateCompatibleDC.argtypes=[V];g.CreateCompatibleBitmap.argtypes=[V,C.c_int,C.c_int];g.SelectObject.argtypes=[V,V]
g.GetPixel.argtypes=[V,C.c_int,C.c_int];g.GetPixel.restype=C.c_uint
g.BitBlt.argtypes=[V]+[C.c_int]*4+[V,C.c_int,C.c_int,C.c_uint];g.StretchBlt.argtypes=[V]+[C.c_int]*4+[V]+[C.c_int]*4+[C.c_uint]
u.CreateWindowExW(0,'STATIC','',0x90000004,300,200,200,100,None,None,None,None)
m=(C.c_byte*48)()
for _ in range(20):
    while u.PeekMessageW(m,None,0,0,1):u.DispatchMessageW(m)
    time.sleep(.01)
s=u.GetDC(None);d=g.CreateCompatibleDC(s);g.SelectObject(d,g.CreateCompatibleBitmap(s,400,300))
r=[g.BitBlt(d,0,0,400,300,s,250,150,0x40CC0020),g.GetPixel(d,150,100),g.GetPixel(d,20,20),g.StretchBlt(d,0,0,200,150,s,250,150,400,300,0xCC0020),g.GetPixel(d,75,50),g.GetPixel(d,5,5)]
""")
    return {"passed": seen[0] == seen[3] == 1 and seen[1] == seen[4] not in (0, 0x302820) and seen[2] == seen[5] == 0x302820, "seen": seen}


def reserved(name):
    seen = script(name, "reserved", """
P="import ctypes as C,sys,time;print(C.windll.user32.RegisterHotKey(None,1,0x4001,0x41),flush=True);time.sleep(float(sys.argv[1]))"
go=lambda s:subprocess.Popen([sys.executable,'-c',P,s],stdout=subprocess.PIPE,text=True)
first=go('60');r=[first.stdout.readline().strip(),go('0').stdout.readline().strip()]
first.kill();first.wait();r.append(go('0').stdout.readline().strip())
""")
    return {"passed": seen == ["1", "0", "1"], "seen": seen}


def alt(name):
    seen = script(name, "alt", """
P=C.WINFUNCTYPE(C.c_ssize_t,V,C.c_uint,C.c_size_t,C.c_ssize_t);log=[]
u.DefWindowProcW.restype=C.c_ssize_t;u.DefWindowProcW.argtypes=[V,C.c_uint,C.c_size_t,C.c_ssize_t]
def proc(h,m,w,p):
    if m in(0x100,0x101,0x104,0x105):log.append((m,w,p>>29&1))
    return u.DefWindowProcW(h,m,w,p)
class K(C.Structure):_fields_=[('s',C.c_uint),('p',P),('a',C.c_int),('b',C.c_int),('i',V),('c',V),('d',V),('e',V),('m',C.c_wchar_p),('n',C.c_wchar_p)]
q=P(proc);u.RegisterClassW(C.byref(K(0,q,0,0,None,None,None,None,None,'AltTest')))
u.CreateWindowExW.restype=V;u.CreateWindowExW.argtypes=[C.c_uint,C.c_wchar_p,C.c_wchar_p,C.c_uint]+[C.c_int]*4+[V]*4
h=u.CreateWindowExW(0,'AltTest','alt',0x10CF0000,100,100,300,200,None,None,None,None);u.SetForegroundWindow.argtypes=[V];u.SetForegroundWindow(h);m=(C.c_byte*48)()
def pump(s):
    e=time.time()+s
    while time.time()<e:
        while u.PeekMessageW(m,None,0,0,1):u.DispatchMessageW(m)
        time.sleep(.002)
def go(keys,count):
    log.clear()
    for key,up in keys:u.keybd_event(key,0,up*2,0);pump(.03)
    until=time.time()+5
    while len(log)<count and time.time()<until:pump(.01)
    pump(.05);return list(log)
pump(.1);use=[(18,0),(0x7C,0),(0x7C,1),(18,1)];r=[go([(18,0),(18,1)],2),go(use,4)];u.RegisterHotKey(None,1,0x4001,0x7C);r+=[go(use,3),go([(18,0),(0x7C,0),(18,1),(0x7C,1)],3)]
""")
    down, up, plain, key, back = (0x104, 18, 1), (0x105, 18, 0), (0x101, 18, 0), (0x104, 0x7C, 1), (0x105, 0x7C, 1)
    return {"passed": seen == [[down, up], [down, key, back, plain], [down, back, plain], [down, up, (0x101, 0x7C, 0)]], "seen": seen}


def hooks(name):
    seen = script(name, "hooks", """
P=C.WINFUNCTYPE(C.c_ssize_t,C.c_int,C.c_size_t,C.c_ssize_t);f=P(lambda a,b,c:0)
def fill():return [h for h in (u.SetWindowsHookExW(13,f,None,0) for _ in range(140)) if h]
a=fill();b=[bool(u.UnhookWindowsHookEx(h)) for h in a];m=C.create_string_buffer(64)
while u.PeekMessageW(m,None,0,0,1):u.DispatchMessageW(m)
c=fill();r=(len(a),all(b),len(c))""")
    return {"passed": seen == (128, True, 128), "seen": seen}


if __name__ == "__main__":
    results = {}

    def one(test):
        name = "fault-" + test.__name__.replace("_", "-")
        try:
            tool("create", name)
            results[test.__name__] = test(name)
        except Exception as error:
            results[test.__name__] = {"passed": False, "error": f"{type(error).__name__}: {error}"}
        try:
            tool("destroy", name)
        except RuntimeError as error:
            results[test.__name__].update(passed=False, cleanup=str(error))

    every = [escape, small, leak, large, accents, rendering, locks, torn, stall, race, leaving, hooks, shot, reserved, alt, impostor, second_host, frozen, sweep, stray, orphan, leftover, visible_host, hung, neighbour, dos_text]
    chosen = [test for test in every if not sys.argv[1:] or test.__name__ in sys.argv[1:]]
    threads = [threading.Thread(target=one, args=(test,)) for test in chosen]
    [thread.start() for thread in threads]
    [thread.join() for thread in threads]
    for name, result in results.items():
        print("ok  " if result["passed"] else "FAIL", name, json.dumps({key: value for key, value in result.items() if key != "passed"}, ensure_ascii=False))
    raise SystemExit(not all(result["passed"] for result in results.values()))
