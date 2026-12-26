import json, os, pathlib, time

from acceptance import prepare
from agent import Agent

out = pathlib.Path(__file__).resolve().parent.parent / "results" / "tools"
out.mkdir(parents=True, exist_ok=True)
prepare(out)
(out / "page.html").write_text("<title>tools</title><label><input type=checkbox>Gift</label><label><input type=radio name=r>Dark</label><button>Go</button><button>Go</button><input aria-label=box><select aria-label=size><option>S<option>L</select><p id=p></p><script>setTimeout(()=>p.textContent='arrived late',2500)</script>")
agent, checks = Agent(), {}


def use(tool_name, /, **arguments):
    said = agent.use(tool_name, **arguments)
    return {} if said == "ok" else json.loads(said)



def refused(tool_name, /, **arguments):
    try:
        agent.use(tool_name, **arguments)
        return ""
    except RuntimeError as error:
        return str(error)


try:
    ended = use("launch", command='cmd.exe /c "echo hello & exit 3"')
    checks["command output"] = ended["exit_code"] == 3 and "hello" in ended["output"]
    page = use("open_url", url=(out / "page.html").as_uri())["window"]
    use("wait_for", text="Gift")
    clock = time.time()
    use("wait_for", text="arrived late")
    checks["wait_for"] = 0.5 < time.time() - clock < 5 and "did not appear" in refused("wait_for", text="never", seconds=0.5)
    use("invoke", name="Gift"), use("invoke", name="Dark")
    seen = {one["name"]: one for one in use("elements")["elements"]}
    checks["toggle and select"] = seen["Gift"]["checked"] and seen["Dark"]["selected"]
    both = refused("invoke", name="Go")
    checks["two of a name"] = "2 controls" in both and "done" in use("invoke", name=both.split(": ")[1].split(", ")[1])
    use("set_value", name="box", value="set é")
    checks["set_value"] = use("elements", find="box")["elements"][0]["value"] == "set é"
    use("invoke", name="box")
    use("key", keys="ctrl+a")
    checks["typing reports the field"] = use("type_text", text="typed")["focused"]["value"] == "typed"
    use("key", keys="ctrl+a 1 5 a A")
    checks["digits and capitals"] = use("elements", find="box")["elements"][0]["value"] == "15aA"
    box = use("elements", find="box")["elements"][0]
    checks["click reports focus"] = use("click", x=box["x"], y=box["y"]).get("focused", {}).get("name") == "box"
    checks["set_value on a list"] = use("set_value", name="size", value="L") == {} and use("elements", find="size")["elements"][0]["value"] == "L" and "still holds" in refused("set_value", name="size", value="XXL")
    said = use("invoke", name="Gift")
    checks["reports changes"] = any("checked=false" in one for one in said["appeared"])
    pad = use("launch", command=(out / "notepad" / "notepad.exe").as_posix())["window"]
    order = lambda: [(one["hwnd"], one["front"], one["minimized"]) for one in use("windows")["windows"]]
    use("activate", hwnd=page["hwnd"])
    first = order()
    use("activate", hwnd=pad["hwnd"])
    second = order()
    checks["activate raises"] = first[0] == (page["hwnd"], True, False) and second[0] == (pad["hwnd"], True, False)
    use("place", hwnd=pad["hwnd"], x=300, y=200, width=700, height=400)
    use("drag", x1=600, y1=215, x2=700, y2=315)
    now = next(one for one in use("windows")["windows"] if one["hwnd"] == pad["hwnd"])
    checks["title bar drag"] = (now["x"], now["y"], now["width"]) == (400, 300, 700)
    minimize = next(one for one in use("elements", hwnd=pad["hwnd"])["elements"] if one["name"] in ("Réduire", "Minimize"))
    use("click", x=minimize["x"], y=minimize["y"])
    checks["minimize"] = (pad["hwnd"], False, True) in order()
    use("activate", hwnd=pad["hwnd"])
    checks["restore"] = order()[0] == (pad["hwnd"], True, False)
    use("place", hwnd=pad["hwnd"], x=page["x"], y=page["y"])
    small = agent.use("screenshot", hwnd=page["hwnd"])
    (out / "window.png").write_bytes(small)
    checks["window screenshot"] = int.from_bytes(small[16:20]) == page["width"]
    checks["quit"] = use("quit", pid=page["pid"])["exited"]
    checks["quit refuses others"] = "not one of" in refused("quit", pid=os.getpid(), force=True)
    app = use("launch", command=(out / "notes" / "Notes.exe").as_posix() + " {profile}/notes.txt")
    pixels = (out / "wpf.png")
    pixels.write_bytes(agent.use("screenshot", hwnd=app["window"]["hwnd"]))
    checks["WPF is drawn"] = pixels.stat().st_size > 9000
    icons = []
    until = time.time() + 8
    while not icons and time.time() < until:
        icons = use("tray")["icons"]
        time.sleep(0.2)
    shut = use("close", hwnd=app["window"]["hwnd"])
    checks["close reports the app lives on"] = not shut["window_open"] and shut["app_running"] and len(shut["tray"]) == 1
    menu = use("tray_click", icon=icons[0]["icon"], button="right")
    checks["tray menu items"] = any(one["name"] == "Quit" for one in menu["items"])
    use("invoke", name=next(one["name"] for one in menu["items"] if one["name"] == "Quit"), hwnd=menu["menu"])
    time.sleep(2)
    checks["quit from the tray"] = use("output", pid=app["pid"])["exit_code"] == 0
    checks["app output"] = "notes loaded: 0" in use("output", pid=app["pid"])["output"]
    checks["quit after exit"] = use("quit", pid=app["pid"], force=True)["how"] == "it had already ended"
except Exception as error:
    checks[f"stopped: {type(error).__name__}: {error}"] = False
finally:
    agent.process.stdin.close()
    agent.process.wait(20)
for name, passed in checks.items():
    print("ok  " if passed else "FAIL", name)
raise SystemExit(not all(checks.values()))
