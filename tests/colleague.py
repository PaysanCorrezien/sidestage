import ctypes as C, ctypes.wintypes as W, json, random, sys, time

seconds, V = float(sys.argv[1]), C.c_void_p
user, kernel = C.WinDLL("user32"), C.WinDLL("kernel32")
for call, result, args in (("CreateWindowExW", V, [W.DWORD, W.LPCWSTR, W.LPCWSTR, W.DWORD, C.c_int, C.c_int, C.c_int, C.c_int, V, V, V, V]), ("GetForegroundWindow", V, []), ("SetForegroundWindow", W.BOOL, [V]), ("DestroyWindow", W.BOOL, [V]), ("GetWindowTextW", C.c_int, [V, W.LPWSTR, C.c_int]), ("GetClipboardData", V, [W.UINT]), ("SendInput", W.UINT, [W.UINT, V, C.c_int])):
    getattr(user, call).restype, getattr(user, call).argtypes = result, args
kernel.GlobalLock.restype, kernel.GlobalLock.argtypes, kernel.GlobalUnlock.argtypes = V, [V], [V]
kernel.GetTickCount.restype = W.DWORD
user.SetProcessDPIAware()


class Key(C.Structure):
    _fields_ = [("type", W.DWORD), ("pad", W.DWORD), ("key", W.WORD), ("scan", W.WORD), ("flags", W.DWORD), ("time", W.DWORD), ("gap", W.DWORD), ("extra", C.c_size_t), ("tail", C.c_byte * 8)]


if "--take-over" not in sys.argv:
    sys.exit("this types on the visible desktop; add --take-over if nobody is using the PC")
clipboard = user.CountClipboardFormats() == 0
front, start, message = user.GetForegroundWindow(), W.POINT(), W.MSG()
user.GetCursorPos(C.byref(start))
mine = [user.CreateWindowExW(8, "EDIT", "", 0x10C80044, 60 + 460 * index, 60, 440, 260, None, None, None, None) for index in range(2)]
places = [(200 + 460 * index, 200) for index in range(2)]
wanted, here, stopped, problems = ["", ""], 0, None, []
report = {"typed": 0, "switches": 0, "pastes": 0, "checks": 0}


def pump(pause):
    end = time.time() + pause
    while True:
        while user.PeekMessageW(C.byref(message), None, 0, 0, 1):
            user.TranslateMessage(C.byref(message))
            user.DispatchMessageW(C.byref(message))
        if time.time() >= end:
            return
        time.sleep(0.001)


def text(index):
    room = C.create_unicode_buffer(60000)
    user.GetWindowTextW(mine[index], room, 60000)
    return room.value


def tap(*keys):
    mine_in_front()
    for key in keys:
        user.keybd_event(key, 0, 1 if key in (0x23, 0x24) else 0, 0)
    for key in reversed(keys):
        user.keybd_event(key, 0, 3 if key in (0x23, 0x24) else 2, 0)
    pump(0.03)


class Interrupted(Exception):
    pass


def mine_in_front():
    if user.GetForegroundWindow() not in mine:
        raise Interrupted("another window came to the front")


def write(line):
    for letter in line:
        mine_in_front()
        pair = (Key * 2)()
        for up in (0, 1):
            pair[up].type, pair[up].scan, pair[up].flags = 1, ord(letter), 4 | 2 * up
        user.SendInput(2, pair, 40)
        pump(random.uniform(0.004, 0.02))


def go(index):
    global here
    here = index
    user.SetCursorPos(*places[index])
    user.mouse_event(2, 0, 0, 0, 0)
    pump(0.02)
    user.mouse_event(4, 0, 0, 0, 0)
    pump(0.03)
    tap(0x11, 0x23)


end = time.time() + seconds
try:
    go(0)
    while time.time() < end:
        point = W.POINT()
        user.GetCursorPos(C.byref(point))
        if (point.x, point.y) != places[here]:
            stopped = "the pointer moved by itself or someone came back"
            break
        if user.GetForegroundWindow() != mine[here]:
            stopped = "another window came to the front"
            break
        kind = random.random()
        if kind < 0.6:
            line = f"me {report['typed']} "
            write(line)
            wanted[here] += line
            report["typed"] += 1
        elif kind < 0.8:
            go(1 - here)
            report["switches"] += 1
        elif clipboard and wanted[here]:
            tap(0x11, 0x41)
            tap(0x11, 0x43)
            go(1 - here)
            tap(0x11, 0x41)
            tap(0x11, 0x56)
            wanted[here] = wanted[1 - here]
            report["pastes"] += 1
        pump(0.05)
        report["checks"] += 1
        if text(here) != wanted[here]:
            problems.append(f"got {text(here)[-60:]!r} wanted {wanted[here][-60:]!r}")
            wanted[here] = text(here)
        if len(wanted[here]) > 1500:
            tap(0x11, 0x41)
            tap(0x2E)
            wanted[here] = ""
except Interrupted as error:
    stopped = str(error)
finally:
    for key in (0x11, 0x12):
        user.keybd_event(key, 0, 2, 0)
    if stopped is None:
        user.SetForegroundWindow(front)
        user.SetCursorPos(start.x, start.y)
    if clipboard and user.OpenClipboard(None):
        user.EmptyClipboard()
        user.CloseClipboard()
    for one in mine:
        user.DestroyWindow(one)
print(json.dumps({**report, "clipboard_used": clipboard, "problems": problems[:6], "problem_count": len(problems), "stopped": stopped}))
raise SystemExit(bool(problems or stopped))
