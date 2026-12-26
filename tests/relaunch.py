import json, pathlib, shutil, time

from acceptance import prepare
from agent import Agent

root = pathlib.Path(__file__).resolve().parent.parent
out = root / "results" / "relaunch"
shutil.rmtree(out, ignore_errors=True)
prepare(out)
shutil.copytree(root / "examples" / "notes", out, dirs_exist_ok=True)
source, agent, checks = out / "Notes.cs", Agent(), {}


def full(tool, /, **arguments):
    result = agent.ask("tools/call", name=tool, arguments=arguments)
    text = result["content"][0]["text"]
    image = next((part for part in result["content"] if part["type"] == "image"), None)
    return bool(result.get("isError")), text, image


def use(tool, /, **arguments):
    failed, text, _ = full(tool, **arguments)
    if failed:
        raise RuntimeError(text)
    return {} if text == "ok" else json.loads(text)


def names():
    return [one["name"] for one in use("elements")["elements"]]


try:
    checks["needs a launch first"] = "launch first" in full("relaunch")[1]
    built = use("launch", command="cmd.exe /c .\\build.cmd", folder=str(out))
    checks["first build"] = built["exit_code"] == 0
    first = use("launch", command=(out / "Notes.exe").as_posix() + " {profile}/notes.txt")
    use("place", hwnd=first["window"]["hwnd"], x=222, y=111, width=900, height=600)
    use("invoke", name="New note")
    use("type_text", text="Survives a rebuild\n")
    source.write_text(source.read_text().replace("Field notes", "Lab notes"))
    clock = time.time()
    failed, text, image = full("relaunch", build="build.cmd", folder=str(out), force=True)
    told = json.loads(text)
    print("one round", round(time.time() - clock, 2), "s", {key: told[key] for key in ("close_ms", "build_seconds", "window_ms")})
    window = use("windows")["windows"][0]
    checks["new build is running"] = not failed and "Lab notes" in names() and "Survives a rebuild" in names()
    checks["same place"] = (window["x"], window["y"], window["width"], window["height"]) == (222, 111, 900, 600)
    checks["screenshot came back"] = bool(image)
    good = source.read_text()
    source.write_text(good.replace("static void Main", "static void Main oops"))
    failed, text, _ = full("relaunch", build="build.cmd", folder=str(out), force=True)
    checks["failed build explains itself"] = failed and "exit code 1" in text and "Notes.cs(" in text
    source.write_text(good)
    failed, text, _ = full("relaunch", build="ping -n 4 127.0.0.1 >nul & build.cmd", folder=str(out), seconds=1, force=True)
    slow = json.loads(text)
    checks["slow build keeps going"] = slow["building"] and "still running" in full("relaunch", build="build.cmd")[1]
    failed, text, image = full("relaunch")
    checks["and can be waited for"] = not failed and bool(image) and "Lab notes" in names()
    failed, text, _ = full("relaunch", force=True)
    checks["restart without a build"] = not failed and json.loads(text)["build_seconds"] < 3
    failed, text, _ = full("relaunch")
    checks["an app that stays open is kept"] = failed and "still open" in text and "force" in text and use("tray")["icons"]
    pad = use("launch", command=(out / "notepad" / "notepad.exe").as_posix())
    use("type_text", text="not saved yet")
    failed, text, _ = full("relaunch")
    checks["unsaved work is kept"] = failed and "unsaved" in text and pad["pid"] in [one["pid"] for one in use("windows")["windows"]]
except Exception as error:
    checks[f"stopped: {type(error).__name__}: {error}"] = False
finally:
    agent.process.stdin.close()
    agent.process.wait(20)
for name, passed in checks.items():
    print("ok  " if passed else "FAIL", name)
raise SystemExit(not all(checks.values()))
