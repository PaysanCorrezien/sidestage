import sys, threading, time

from acceptance import browser
from client import tool

times, problems = [], []


def turn(index):
    for _ in range(int(sys.argv[1])):
        name = f"cleanup-{index}"
        try:
            tool("create", name)
            tool("launch", name, "--", browser(), r"--user-data-dir={profile}\chromium", "--no-first-run", "about:blank")
            time.sleep(1.5)
            clock = time.perf_counter()
            tool("destroy", name)
            times.append(round((time.perf_counter() - clock) * 1000))
        except RuntimeError as error:
            problems.append(str(error))
            time.sleep(3)
            tool("destroy", name)


threads = [threading.Thread(target=turn, args=(index,)) for index in range(3)]
[one.start() for one in threads]
[one.join() for one in threads]
print("destroy ms", sorted(times), "problems", problems)
raise SystemExit(bool(problems))
