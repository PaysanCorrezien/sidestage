import os, pathlib, subprocess, sys, threading, time

here = pathlib.Path(__file__).resolve().parent
code = pathlib.Path(os.environ.get("LOCALAPPDATA", ""), "Programs/Microsoft VS Code/Code.exe").exists()
apps = ["child", "crash", "rivals", "mouse", "bits", "killed", "originals", "edge", *(["code"] if code else [])]
seconds = "61" if "--long" in sys.argv else "20"
WAVES = [
    [["twins.py", "200" if "--long" in sys.argv else "40"], ["faults.py"], ["acceptance.py", "batch", "results/native", seconds, "2", "editor-a=notepad", "editor-b=notepad", "charmap-a=charmap", "notes-a=notes", "notes-b=notes"]],
    [["stress.py", *apps], ["acceptance.py", "batch", "results/web", seconds, "2", "browser-a=chromium", "browser-b=chromium", "both-a=cross", "both-b=cross"]],
    [["tools.py"], ["relaunch.py"], ["sessions.py"], ["idle.py"], ["menus.py", "15", "0"]],
    [["stress.py", "cost"]],
]
failed = []


def one(command):
    began = time.time()
    done = subprocess.run([sys.executable, str(here / command[0]), *command[1:]], capture_output=True, text=True, encoding="utf-8", errors="replace", cwd=here.parent)
    label = " ".join([command[0], *[part for part in command[1:] if "=" in part][:1]])
    print("ok  " if done.returncode == 0 else "FAIL", f"{label} ({time.time() - began:.0f} s)", flush=True)
    if done.returncode:
        failed.append(label)
        lines = [line for line in (done.stdout + done.stderr).splitlines() if not line.startswith("ok  ")]
        print("\n".join("     " + line[:300] for line in lines[-15:]), flush=True)


(here.parent / "results").mkdir(exist_ok=True)
for wave in WAVES:
    threads = [threading.Thread(target=one, args=(command,)) for command in wave]
    [thread.start() for thread in threads]
    [thread.join() for thread in threads]
print("everything passed" if not failed else f"failed: {', '.join(failed)}")
raise SystemExit(bool(failed))
