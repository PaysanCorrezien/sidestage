import ctypes as C, ctypes.wintypes as W, json, random, sys, time

mode, seconds = sys.argv[1], float(sys.argv[2])
V = C.c_void_p
user, kernel = C.WinDLL("user32"), C.WinDLL("kernel32")
for call, result, args in (("CreateWindowExW", V, [W.DWORD, W.LPCWSTR, W.LPCWSTR, W.DWORD, C.c_int, C.c_int, C.c_int, C.c_int, V, V, V, V]), ("GetForegroundWindow", V, []), ("SetForegroundWindow", W.BOOL, [V]), ("DestroyWindow", W.BOOL, [V])):
    getattr(user, call).restype, getattr(user, call).argtypes = result, args
user.SetProcessDPIAware()
kernel.GetTickCount.restype = W.DWORD


if "--take-over" not in sys.argv:
    sys.exit("this clicks on the visible desktop; add --take-over if nobody is using the PC")
front, start, message = user.GetForegroundWindow(), W.POINT(), W.MSG()
user.GetCursorPos(C.byref(start))
mine = [user.CreateWindowExW(8, "EDIT", f"sidestage test {index}", 0x10C80000, 60 + 330 * index, 60, 320, 160, None, None, None, None) for index in range(2)]
done, stopped, where = 0, None, (150, 130)
user.SetCursorPos(*where)
end = time.time() + seconds
try:
    while time.time() < end:
        while user.PeekMessageW(C.byref(message), None, 0, 0, 1):
            user.TranslateMessage(C.byref(message))
            user.DispatchMessageW(C.byref(message))
        point = W.POINT()
        user.GetCursorPos(C.byref(point))
        if (point.x, point.y) != where:
            stopped = "the pointer was moved by someone"
            break
        kind = random.choice(["button", "alt", "switch", "wheel"]) if mode == "all" else mode
        if done and user.GetForegroundWindow() not in mine:
            stopped = "another window came to the front"
            break
        if not done or kind == "switch":
            where = (150 + 330 * (done % 2), 130)
            user.SetCursorPos(*where)
            user.mouse_event(2, 0, 0, 0, 0)
            user.mouse_event(4, 0, 0, 0, 0)
        elif kind == "hold":
            user.mouse_event(2, 0, 0, 0, 0)
            time.sleep(1.5)
            continue
        elif kind == "button":
            user.mouse_event(2, 0, 0, 0, 0)
            time.sleep(random.uniform(0.01, 0.08))
            user.mouse_event(4, 0, 0, 0, 0)
        elif kind == "alt":
            for key, up in ((0x12, 0), (0xE8, 0), (0xE8, 2), (0x12, 2)):
                user.keybd_event(key, 0, up, 0)
        elif kind == "wheel":
            user.mouse_event(0x800, 0, 0, 120, 0)
        done += 1
        time.sleep(random.uniform(0.005, 0.04))
finally:
    user.mouse_event(4, 0, 0, 0, 0)
    user.keybd_event(0x12, 0, 2, 0)
    if stopped is None:
        user.SetForegroundWindow(front)
        user.SetCursorPos(start.x, start.y)
    for one in mine:
        user.DestroyWindow(one)
print(json.dumps({"mode": mode, "actions": done, "stopped": stopped}))
