import json, os, pathlib, subprocess, time

TOOL = pathlib.Path(os.environ.get("SIDESTAGE") or pathlib.Path(__file__).resolve().parent.parent / "target/release/sidestage.exe")


def ask(name, **body):
    until = time.perf_counter() + 10
    while True:
        try:
            pipe = open(rf"\\.\pipe\sidestage-{name}", "r+b", buffering=0)
            break
        except OSError:
            if time.perf_counter() > until:
                raise
            time.sleep(0.002)
    with pipe:
        pipe.write(json.dumps(body).encode() + b"\n")
        reply = b""
        while not reply.endswith(b"\n"):
            part = pipe.read(65536)
            if not part:
                break
            reply += part
    reply = json.loads(reply)
    if "error" in reply:
        raise RuntimeError(reply["error"])
    return reply


def tool(*args):
    done = subprocess.run([str(TOOL), *map(str, args)], capture_output=True, text=True, encoding="utf-8")
    if done.returncode:
        raise RuntimeError(done.stderr.strip())
    return json.loads(done.stdout)
