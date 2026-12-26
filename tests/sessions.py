import json, os, pathlib, subprocess, sys, threading, time

from client import tool
from agent import Agent

out = pathlib.Path(__file__).resolve().parent.parent / "results" / "mcp"
out.mkdir(parents=True, exist_ok=True)
folders = pathlib.Path(os.environ["LOCALAPPDATA"], "Sidestage")


results, problems = {}, []


def work(index):
    try:
        agent = Agent()
        started = tool("list")
        lazy = not any(one["name"].startswith(agent.name) for one in started)
        page = out / f"page-{index}.html"
        page.write_text(f"<title>page</title><input aria-label=box><button onclick='document.title=document.querySelector(\"input\").value'>Send</button><p>agent {index}</p>")
        window = json.loads(agent.use("open_url", url=page.as_uri()))["window"]
        agent.use("click", **agent.point("box"))
        agent.use("type_text", text=f"hello {index} é\"quoted\"")
        agent.use("key", keys="Control+a ctrl+c")
        clip = json.loads(agent.use("read_clipboard"))["text"]
        agent.use("invoke", name="Send")
        time.sleep(0.5)
        titles = [one["title"] for one in json.loads(agent.use("windows"))["windows"]]
        agent.use("scroll", x=400, y=400, direction="down", amount=2)
        (out / f"agent-{index}.png").write_bytes(agent.use("screenshot"))
        try:
            agent.use("launch", command="does-not-exist.exe")
            wrong = "accepted"
        except RuntimeError as error:
            wrong = str(error)
        results[index] = {"tools": len(agent.ask("tools/list")["tools"]), "lazy": lazy, "clip": clip, "sent": any(title.startswith(f"hello {index}") for title in titles), "error": wrong[:60]}
        gate.wait()
        agent.name = next(one["name"] for one in tool("list") if one["name"].startswith(agent.name))
        folder = folders / agent.name
        subprocess.run(["taskkill", "/f", "/pid", str(tool("info", agent.name)["pid"])], capture_output=True)
        time.sleep(1)
        try:
            agent.use("launch", command="cmd.exe")
            notice = "acted"
        except RuntimeError as error:
            notice = str(error)
        results[index]["restart"] = notice.startswith("Your old desktop") and json.loads(agent.use("windows"))["windows"] == []
        clock = time.perf_counter()
        if index == 0:
            agent.process.stdin.close()
            results[index]["silent_end"] = agent.process.stdout.read() == ""
        else:
            agent.process.kill()
        agent.process.wait(20)
        until = time.time() + 15
        while time.time() < until and any(one["name"] == agent.name and one["running"] for one in tool("list")):
            time.sleep(0.1)
        results[index].update(ending="closed" if index == 0 else "killed", ended_s=round(time.perf_counter() - clock, 1), folder_left=folder.exists())
    except Exception as error:
        problems.append(f"{index}: {type(error).__name__}: {error}")
        gate.abort()


gate = threading.Barrier(2)
threads = [threading.Thread(target=work, args=(index,)) for index in range(2)]
[one.start() for one in threads]
[one.join() for one in threads]
last = Agent()
last.process.stdin.close()
last.process.wait(20)
left = sorted(path.name for path in folders.iterdir())
print(json.dumps({"agents": results, "problems": problems, "folders_after_next_start": left}, indent=1, ensure_ascii=False))
good = lambda one: one["lazy"] and one["sent"] and one["restart"]
raise SystemExit(bool(problems) or not all(good(one) for one in results.values()))
