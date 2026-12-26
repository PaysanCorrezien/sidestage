import json, os, time

os.environ["SIDESTAGE_IDLE_MINUTES"] = "0.1"
from client import tool
from agent import Agent

agent = Agent()
running = lambda: [one["name"] for one in tool("list") if one["running"] and one["name"].startswith(agent.name)]
agent.use("launch", command="charmap.exe")
for _ in range(5):
    time.sleep(2)
    agent.use("windows")
kept = bool(running())
time.sleep(14)
closed = not running()
try:
    agent.use("windows")
    told = ""
except RuntimeError as error:
    told = str(error)
fresh = json.loads(agent.use("windows"))["windows"] == []
agent.process.stdin.close()
agent.process.wait(20)
passed = kept and closed and "idle" in told and fresh
print("ok  " if passed else "FAIL", "idle", {"kept_while_used": kept, "closed": closed, "told": told[:60], "fresh": fresh})
raise SystemExit(not passed)
