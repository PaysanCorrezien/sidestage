import ctypes as C, ctypes.wintypes as W, json, os, sys, time

V, L, U = C.c_void_p, C.c_ssize_t, C.c_size_t
user, kernel = C.WinDLL("user32", use_last_error=True), C.WinDLL("kernel32", use_last_error=True)
PROC = C.WINFUNCTYPE(L, V, W.UINT, U, L)
HOOK = C.WINFUNCTYPE(L, C.c_int, U, L)
for library, name, result, args in (
    (user, "CreateWindowExW", V, [W.DWORD, W.LPCWSTR, W.LPCWSTR, W.DWORD, C.c_int, C.c_int, C.c_int, C.c_int, V, V, V, V]), (user, "DefWindowProcW", L, [V, W.UINT, U, L]),
    (user, "SendInput", W.UINT, [W.UINT, V, C.c_int]), (user, "keybd_event", None, [C.c_ubyte, C.c_ubyte, W.DWORD, U]), (user, "GetForegroundWindow", V, []), (user, "SetForegroundWindow", W.BOOL, [V]),
    (user, "SetWindowsHookExW", V, [C.c_int, HOOK, V, W.DWORD]), (user, "CallNextHookEx", L, [V, C.c_int, U, L]), (user, "RegisterHotKey", W.BOOL, [V, C.c_int, W.UINT, W.UINT]),
    (user, "OpenClipboard", W.BOOL, [V]), (user, "SetClipboardData", V, [W.UINT, V]), (user, "GetClipboardData", V, [W.UINT]), (user, "AddClipboardFormatListener", W.BOOL, [V]), (user, "SwitchDesktop", W.BOOL, [V]),
    (user, "OpenDesktopW", V, [W.LPCWSTR, W.DWORD, W.BOOL, W.DWORD]), (user, "GetWindowTextW", C.c_int, [V, W.LPWSTR, C.c_int]), (user, "SetFocus", V, [V]), (user, "GetAsyncKeyState", C.c_short, [C.c_int]), (user, "SetTimer", U, [V, U, W.UINT, V]),
    (kernel, "GlobalAlloc", V, [W.UINT, U]), (kernel, "GlobalLock", V, [V]), (kernel, "GlobalUnlock", W.BOOL, [V])):
    getattr(library, name).restype, getattr(library, name).argtypes = result, args


class Key(C.Structure):
    _fields_ = [("type", W.DWORD), ("pad", W.DWORD), ("key", W.WORD), ("scan", W.WORD), ("flags", W.DWORD), ("time", W.DWORD), ("gap", W.DWORD), ("extra", U), ("tail", C.c_byte * 8)]


class Seen(C.Structure):
    _fields_ = [("key", W.DWORD), ("scan", W.DWORD), ("flags", W.DWORD), ("time", W.DWORD), ("extra", U)]


class Class(C.Structure):
    _fields_ = [("style", W.UINT), ("proc", PROC), ("a", C.c_int), ("b", C.c_int), ("module", V), ("icon", V), ("cursor", V), ("brush", V), ("menu", W.LPCWSTR), ("name", W.LPCWSTR)]


name, out, mark = sys.argv[1], sys.argv[2], int(sys.argv[3])
report = {"hotkeys": 0, "pastes": 0, "typed": 0, "own_marks_in_hook": 0, "foreign_marks_in_hook": 0, "hook_events": 0, "front_is_us": 0, "front_is_other": 0, "updates": 0, "rendered": 0, "held_seen": 0}


def write(text):
    events = (Key * (2 * len(text)))()
    for index, letter in enumerate(text):
        for up in (0, 1):
            event = events[2 * index + up]
            event.type, event.scan, event.flags, event.extra = 1, ord(letter), 4 | 2 * up, mark
    report["typed"] += user.SendInput(len(events), events, 40) // 2


def give(text):
    memory = kernel.GlobalAlloc(2, 2 * len(text) + 2)
    C.memmove(kernel.GlobalLock(memory), C.create_unicode_buffer(text), 2 * len(text) + 2)
    kernel.GlobalUnlock(memory)
    user.SetClipboardData(13, memory)


def watch(code, message, detail):
    event = C.cast(detail, C.POINTER(Seen)).contents
    report["hook_events"] += 1
    if event.extra:
        report["own_marks_in_hook" if event.extra == mark else "foreign_marks_in_hook"] += 1
    if event.key == 0x87:
        return 1
    return user.CallNextHookEx(None, code, message, detail)


def proc(window, message, w, l):
    if message == 0x312:
        mine = user.GetForegroundWindow() == window
        report["front_is_us" if mine else "front_is_other"] += 1
        report["held_seen"] += bool(user.GetAsyncKeyState(0x11) & 0x8000)
        if w == 1:
            report["hotkeys"] += 1
            write(f"{name}:{report['hotkeys']} ")
        elif user.OpenClipboard(window):
            user.EmptyClipboard()
            report["pastes"] += 1
            if report["pastes"] % 2:
                give(f"<{name}={report['pastes']}>")
            else:
                user.SetClipboardData(13, None)
            user.CloseClipboard()
            for key, up in ((0x12, 2), (0x10, 2), (0x11, 0), (0x56, 0), (0x56, 2), (0x11, 2)):
                user.keybd_event(key, 0, up, mark)
        return 0
    if message == 0x305:
        report["rendered"] += 1
        give(f"<{name}={report['pastes']}>")
        return 0
    if message == 0x31D:
        report["updates"] += 1
    if message == 7:
        user.SetFocus(edit)
    if message == 0x113:
        text = C.create_unicode_buffer(65536)
        user.GetWindowTextW(edit, text, 65536)
        report["text"] = text.value
        with open(out + ".new", "w") as file:
            json.dump(report, file)
        try:
            os.replace(out + ".new", out)
        except OSError:
            pass
    if message == 2:
        user.PostQuitMessage(0)
    return user.DefWindowProcW(window, message, w, l)


keep, edit = (PROC(proc), HOOK(watch)), None
kind = Class()
kind.proc, kind.name, kind.brush = keep[0], "SidestageFixture", 6
user.RegisterClassW(C.byref(kind))
window = user.CreateWindowExW(0, "SidestageFixture", f"Fixture {name}", 0x10CF0000, 80, 80, 700, 420, None, None, None, None)
edit = user.CreateWindowExW(0, "EDIT", "", 0x50200044, 0, 0, 680, 380, window, None, None, None)
user.SendMessageW(edit, 0xC5, 0, 0)
user.SetFocus(edit)
report["registered"] = [bool(user.RegisterHotKey(window, 1, 7, 0x86)), bool(user.RegisterHotKey(window, 2, 7, 0x85))]
report["hook"] = bool(user.SetWindowsHookExW(13, keep[1], None, 0))
report["listening"] = bool(user.AddClipboardFormatListener(window))
report["switch_refused"] = not user.SwitchDesktop(user.OpenDesktopW("Default", 0, False, 0x101))
report["front_set"] = bool(user.SetForegroundWindow(window))
user.SetTimer(window, 1, 150, None)
message = W.MSG()
while user.GetMessageW(C.byref(message), None, 0, 0) > 0:
    user.TranslateMessage(C.byref(message))
    user.DispatchMessageW(C.byref(message))
